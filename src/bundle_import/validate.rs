use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::de::DeserializeOwned;

use crate::bundle_import::types::*;
use crate::local_time;
use crate::sha256::sha256_hex;

const VALID_CHART_EFFECTS: &[&str] = &[
    "restoration",
    "sealant",
    "crown",
    "veneer",
    "root_canal",
    "post_core",
    "bridge_retainer",
    "pontic",
    "implant",
    "extraction",
];

const VALID_PROVIDER_ROLES: &[&str] = &["dentist", "hygienist"];
const VALID_OPERATORY_KINDS: &[&str] = &["chair", "note_lane"];
const VALID_SEX_VALUES: &[&str] = &["female", "male", "other", "F", "M", "X", "U"];
const VALID_APPOINTMENT_STATUSES: &[&str] = &["scheduled", "completed", "cancelled", "no-show"];
const VALID_APPOINTMENT_CONFIRMATIONS: &[&str] = &["unconfirmed", "left message", "confirmed"];
const VALID_APPOINTMENT_FLOWS: &[&str] = &["none", "arrived", "seated", "checked out"];
const VALID_EVENT_TYPES: &[&str] = &[
    "booked",
    "unconfirmed",
    "left message",
    "confirmed",
    "arrived",
    "seated",
    "checked out",
    "completed",
    "cancelled",
    "no-show",
];
const VALID_MATERIALS: &[&str] = &[
    "amalgam",
    "composite",
    "gold",
    "porcelain_ceramic",
    "porcelain_fused_to_metal",
    "glass_ionomer",
    "temporary",
    "unknown",
];
const VALID_ALLOYS: &[&str] = &["high_noble", "noble", "base"];
const VALID_DEDUCTIBLE_KINDS: &[&str] = &["unknown", "unlimited", "amount"];
const VALID_COINSURANCE_KINDS: &[&str] = &["unknown", "percent"];
const VALID_ANNUAL_MAX_KINDS: &[&str] = &["unknown", "unlimited", "amount"];
const VALID_PLAN_KINDS: &[&str] = &["ppo", "dhmo"];
const VALID_FREQUENCY_CATEGORIES: &[&str] = &[
    "exam",
    "xray",
    "prophy",
    "fluoride",
    "perio",
    "limited_exam",
    "pa",
    "crown",
];
const VALID_SUBSCRIBER_RELATIONSHIPS: &[&str] = &["self", "spouse", "child", "other"];
const VALID_COVERAGE_ORDINALS: &[&str] = &["primary", "secondary"];
const VALID_ACCUMULATOR_SCOPES: &[&str] = &["patient", "family"];
const VALID_PLAN_ITEM_STATUSES: &[&str] = &["proposed", "accepted", "declined"];
const VALID_CLINICAL_NOTE_KINDS: &[&str] = &["progress", "procedure", "communication"];
const VALID_PERIO_SITES: &[&str] = &["DB", "B", "MB", "DL", "L", "ML"];
const VALID_DOCUMENT_KINDS: &[&str] = &[
    "radiograph",
    "photo",
    "scan",
    "form",
    "perio_chart",
    "narrative",
    "insurance_card",
    "cbct",
    "other",
];

pub(crate) fn load_and_validate(
    bundle_dir: &Path,
    now_utc: DateTime<Utc>,
) -> Result<ValidatedBundle, BundleError> {
    let manifest_path = bundle_dir.join(MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Err(BundleError::MissingManifest(manifest_path));
    }
    let manifest_bytes = fs::read(&manifest_path)?;
    let manifest: BundleManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|failure| BundleError::InvalidField {
            file: MANIFEST_FILE.to_string(),
            line: None,
            detail: failure.to_string(),
        })?;
    validate_manifest(&manifest)?;
    check_directory_files(bundle_dir, &manifest)?;

    let practice_bytes = read_and_verify_file(bundle_dir, PRACTICE_FILE, &manifest, true)?;
    let practice: PracticeFile =
        serde_json::from_slice(&practice_bytes).map_err(|failure| BundleError::InvalidField {
            file: PRACTICE_FILE.to_string(),
            line: None,
            detail: failure.to_string(),
        })?;
    validate_practice(&practice)?;

    let practice_tz = local_time::parse_zone(&practice.timezone)
        .map_err(|_| BundleError::UnknownTimezone(practice.timezone.clone()))?;
    let practice_today = now_utc.with_timezone(&practice_tz).date_naive();
    if let Some(cutoff) = &manifest.cutoff_on {
        let cutoff_date = parse_iso_date(MANIFEST_FILE, None, "cutoff_on", cutoff)?;
        if cutoff_date >= practice_today {
            return Err(BundleError::CutoffNotInPast {
                cutoff_on: cutoff.clone(),
                practice_today: practice_today.format("%Y-%m-%d").to_string(),
            });
        }
    }

    let procedure_codes: Vec<ProcedureCodeRow> =
        read_optional_jsonl(bundle_dir, PROCEDURE_CODES_FILE, &manifest)?;
    validate_procedure_codes(&procedure_codes)?;

    let providers: Vec<ProviderRow> = read_optional_jsonl(bundle_dir, PROVIDERS_FILE, &manifest)?;
    validate_providers(&providers)?;

    let operatories: Vec<OperatoryRow> =
        read_optional_jsonl(bundle_dir, OPERATORIES_FILE, &manifest)?;
    validate_operatories(&operatories)?;

    let patients: Vec<PatientRow> = read_optional_jsonl(bundle_dir, PATIENTS_FILE, &manifest)?;
    validate_patients(&patients)?;

    let responsible_parties: Vec<ResponsiblePartyRow> =
        read_optional_jsonl(bundle_dir, RESPONSIBLE_PARTIES_FILE, &manifest)?;
    validate_responsible_parties(&responsible_parties)?;

    let insurance_carriers: Vec<InsuranceCarrierRow> =
        read_optional_jsonl(bundle_dir, INSURANCE_CARRIERS_FILE, &manifest)?;
    validate_insurance_carriers(&insurance_carriers)?;

    let insurance_plans: Vec<InsurancePlanRow> =
        read_optional_jsonl(bundle_dir, INSURANCE_PLANS_FILE, &manifest)?;
    validate_insurance_plans(&insurance_plans)?;

    let patient_coverages: Vec<PatientCoverageRow> =
        read_optional_jsonl(bundle_dir, PATIENT_COVERAGES_FILE, &manifest)?;
    validate_patient_coverages(&patient_coverages)?;

    let appointment_types: Vec<AppointmentTypeRow> =
        read_optional_jsonl(bundle_dir, APPOINTMENT_TYPES_FILE, &manifest)?;
    validate_appointment_types(&appointment_types)?;

    let availability_rules: Vec<AvailabilityRuleRow> =
        read_optional_jsonl(bundle_dir, AVAILABILITY_RULES_FILE, &manifest)?;
    validate_availability_rules(&availability_rules)?;

    let appointments: Vec<AppointmentRow> =
        read_optional_jsonl(bundle_dir, APPOINTMENTS_FILE, &manifest)?;
    validate_appointments(&appointments)?;

    let completed_procedures: Vec<CompletedProcedureRow> =
        read_optional_jsonl(bundle_dir, COMPLETED_PROCEDURES_FILE, &manifest)?;
    validate_completed_procedures(&completed_procedures)?;

    let plans: Vec<TreatmentPlanRow> =
        read_optional_jsonl(bundle_dir, TREATMENT_PLANS_FILE, &manifest)?;
    validate_plans(&plans)?;

    let clinical_notes: Vec<ClinicalNoteRow> =
        read_optional_jsonl(bundle_dir, CLINICAL_NOTES_FILE, &manifest)?;
    validate_clinical_notes(&clinical_notes)?;

    let perio_exams: Vec<PerioExamRow> =
        read_optional_jsonl(bundle_dir, PERIO_EXAMS_FILE, &manifest)?;
    validate_perio_exams(&perio_exams)?;

    let documents: Vec<DocumentRow> = read_optional_jsonl(bundle_dir, DOCUMENTS_FILE, &manifest)?;
    validate_documents(&documents)?;

    let opening_balances: Vec<OpeningBalanceRow> =
        read_optional_jsonl(bundle_dir, OPENING_BALANCES_FILE, &manifest)?;
    validate_opening_balances(&opening_balances)?;

    let historical_ledger_lines: Vec<HistoricalLedgerLineRow> =
        read_optional_jsonl(bundle_dir, HISTORICAL_LEDGER_LINES_FILE, &manifest)?;
    validate_historical_ledger_lines(&historical_ledger_lines, manifest.cutoff_on.as_deref())?;

    let historical_claims: Vec<HistoricalClaimRow> =
        read_optional_jsonl(bundle_dir, HISTORICAL_CLAIMS_FILE, &manifest)?;
    validate_historical_claims(&historical_claims)?;

    let recall_types: Vec<RecallTypeRow> =
        read_optional_jsonl(bundle_dir, RECALL_TYPES_FILE, &manifest)?;
    validate_recall_types(&recall_types)?;

    let patient_recalls: Vec<PatientRecallRow> =
        read_optional_jsonl(bundle_dir, PATIENT_RECALLS_FILE, &manifest)?;
    validate_patient_recalls(&patient_recalls)?;

    let exceptions: Vec<ImportException> =
        read_optional_jsonl(bundle_dir, EXCEPTIONS_FILE, &manifest)?;
    validate_exceptions(&exceptions)?;

    let reconciliation_totals = if manifest.files.contains_key(RECONCILIATION_TOTALS_FILE) {
        let bytes = read_and_verify_file(bundle_dir, RECONCILIATION_TOTALS_FILE, &manifest, false)?;
        let totals: ReconciliationTotalsFile =
            serde_json::from_slice(&bytes).map_err(|failure| BundleError::InvalidField {
                file: RECONCILIATION_TOTALS_FILE.to_string(),
                line: None,
                detail: failure.to_string(),
            })?;
        validate_reconciliation_totals(&totals)?;
        Some(totals)
    } else {
        None
    };

    Ok(ValidatedBundle {
        manifest,
        practice,
        procedure_codes,
        providers,
        operatories,
        patients,
        responsible_parties,
        insurance_carriers,
        insurance_plans,
        patient_coverages,
        appointment_types,
        availability_rules,
        appointments,
        completed_procedures,
        plans,
        clinical_notes,
        perio_exams,
        documents,
        opening_balances,
        historical_ledger_lines,
        historical_claims,
        recall_types,
        patient_recalls,
        exceptions,
        reconciliation_totals,
    })
}

fn validate_manifest(manifest: &BundleManifest) -> Result<(), BundleError> {
    let known_files = match manifest.format_version {
        FORMAT_VERSION => KNOWN_MANIFEST_FILES,
        FORMAT_VERSION_V2 => KNOWN_MANIFEST_FILES_V2,
        other => return Err(BundleError::UnsupportedFormatVersion(other)),
    };
    if !is_valid_slug(&manifest.source_system) {
        return Err(invalid(
            MANIFEST_FILE,
            None,
            "source_system must match ^[a-z0-9][a-z0-9_-]*$",
        ));
    }
    require_trimmed_non_blank(
        MANIFEST_FILE,
        None,
        "source_version",
        &manifest.source_version,
    )?;
    parse_utc_timestamp(MANIFEST_FILE, None, "exported_at", &manifest.exported_at)?;

    if !manifest.files.contains_key(PRACTICE_FILE) {
        return Err(BundleError::MissingFile(PRACTICE_FILE.to_string()));
    }
    for (name, entry) in &manifest.files {
        if !known_files.contains(&name.as_str()) {
            return Err(BundleError::UnknownManifestFile(name.clone()));
        }
        if entry.sha256.len() != 64
            || !entry
                .sha256
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(invalid(
                MANIFEST_FILE,
                None,
                &format!("files.{name}.sha256 must be 64 lowercase hex characters"),
            ));
        }
    }
    let practice_entry = &manifest.files[PRACTICE_FILE];
    if practice_entry.rows != 1 {
        return Err(BundleError::RowCountMismatch {
            file: PRACTICE_FILE.to_string(),
            expected: practice_entry.rows,
            actual: 1,
        });
    }
    if let Some(reconcile_entry) = manifest.files.get(RECONCILIATION_TOTALS_FILE)
        && reconcile_entry.rows != 1
    {
        return Err(BundleError::RowCountMismatch {
            file: RECONCILIATION_TOTALS_FILE.to_string(),
            expected: reconcile_entry.rows,
            actual: 1,
        });
    }
    Ok(())
}

fn check_directory_files(bundle_dir: &Path, manifest: &BundleManifest) -> Result<(), BundleError> {
    for entry in fs::read_dir(bundle_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == MANIFEST_FILE || IGNORED_OS_FILES.contains(&name.as_str()) {
            continue;
        }
        if !manifest.files.contains_key(&name) {
            return Err(BundleError::UnlistedBundleFile(name));
        }
    }
    Ok(())
}

fn read_and_verify_file(
    bundle_dir: &Path,
    name: &str,
    manifest: &BundleManifest,
    required: bool,
) -> Result<Vec<u8>, BundleError> {
    let Some(entry) = manifest.files.get(name) else {
        if required {
            return Err(BundleError::MissingFile(name.to_string()));
        }
        return Ok(Vec::new());
    };
    let path = bundle_dir.join(name);
    if !path.is_file() {
        return Err(BundleError::MissingFile(name.to_string()));
    }
    let bytes = fs::read(&path)?;
    let actual = sha256_hex(&bytes);
    if actual != entry.sha256 {
        return Err(BundleError::ChecksumMismatch {
            file: name.to_string(),
            expected: entry.sha256.clone(),
            actual,
        });
    }
    Ok(bytes)
}

fn read_optional_jsonl<T: DeserializeOwned>(
    bundle_dir: &Path,
    name: &str,
    manifest: &BundleManifest,
) -> Result<Vec<T>, BundleError> {
    let Some(entry) = manifest.files.get(name) else {
        return Ok(Vec::new());
    };
    let bytes = read_and_verify_file(bundle_dir, name, manifest, true)?;
    let text = String::from_utf8(bytes).map_err(|failure| BundleError::InvalidField {
        file: name.to_string(),
        line: None,
        detail: format!("file is not valid UTF-8: {failure}"),
    })?;
    let mut rows = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        if raw_line.trim().is_empty() {
            return Err(invalid(
                name,
                Some(line_number),
                "blank lines are not allowed in NDJSON streams",
            ));
        }
        let parsed: T =
            serde_json::from_str(raw_line).map_err(|failure| BundleError::InvalidField {
                file: name.to_string(),
                line: Some(line_number),
                detail: failure.to_string(),
            })?;
        rows.push(parsed);
    }
    if rows.len() as u64 != entry.rows {
        return Err(BundleError::RowCountMismatch {
            file: name.to_string(),
            expected: entry.rows,
            actual: rows.len() as u64,
        });
    }
    Ok(rows)
}

fn validate_practice(practice: &PracticeFile) -> Result<(), BundleError> {
    require_trimmed_non_blank(PRACTICE_FILE, None, "name", &practice.name)?;
    local_time::parse_zone(&practice.timezone)
        .map_err(|_| BundleError::UnknownTimezone(practice.timezone.clone()))?;
    if practice.buildings.is_empty() {
        return Err(invalid(
            PRACTICE_FILE,
            None,
            "buildings must contain at least one building",
        ));
    }
    if practice.offices.is_empty() {
        return Err(invalid(
            PRACTICE_FILE,
            None,
            "offices must contain at least one office",
        ));
    }
    let mut building_ids = BTreeSet::new();
    for building in &practice.buildings {
        require_trimmed_non_blank(
            PRACTICE_FILE,
            None,
            "buildings[].source_id",
            &building.source_id,
        )?;
        if !building_ids.insert(building.source_id.as_str()) {
            return Err(invalid(
                PRACTICE_FILE,
                None,
                &format!("duplicate building source_id: {}", building.source_id),
            ));
        }
        local_time::parse_zone(&building.timezone)
            .map_err(|_| BundleError::UnknownTimezone(building.timezone.clone()))?;
    }
    let mut office_ids = BTreeSet::new();
    for office in &practice.offices {
        require_trimmed_non_blank(
            PRACTICE_FILE,
            None,
            "offices[].source_id",
            &office.source_id,
        )?;
        require_trimmed_non_blank(PRACTICE_FILE, None, "offices[].name", &office.name)?;
        if !office_ids.insert(office.source_id.as_str()) {
            return Err(invalid(
                PRACTICE_FILE,
                None,
                &format!("duplicate office source_id: {}", office.source_id),
            ));
        }
        if !building_ids.contains(office.building_source_id.as_str()) {
            return Err(invalid(
                PRACTICE_FILE,
                None,
                &format!(
                    "office {} references unknown building_source_id {}",
                    office.source_id, office.building_source_id
                ),
            ));
        }
    }
    Ok(())
}

fn validate_procedure_codes(rows: &[ProcedureCodeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PROCEDURE_CODES_FILE, line, "code", &row.code)?;
        require_trimmed_non_blank(PROCEDURE_CODES_FILE, line, "description", &row.description)?;
        if let Some(effect) = &row.chart_effect {
            require_enum(
                PROCEDURE_CODES_FILE,
                line,
                "chart_effect",
                effect,
                VALID_CHART_EFFECTS,
            )?;
        }
    }
    Ok(())
}

fn validate_providers(rows: &[ProviderRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PROVIDERS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(PROVIDERS_FILE, line, "name", &row.name)?;
        if let Some(role) = &row.role {
            require_enum(PROVIDERS_FILE, line, "role", role, VALID_PROVIDER_ROLES)?;
        }
        if let Some(terminated) = &row.terminated_on {
            parse_iso_date(PROVIDERS_FILE, line, "terminated_on", terminated)?;
        }
        for membership in &row.offices {
            require_trimmed_non_blank(
                PROVIDERS_FILE,
                line,
                "offices[].office_source_id",
                &membership.office_source_id,
            )?;
            let from = parse_iso_date(
                PROVIDERS_FILE,
                line,
                "offices[].effective_from",
                &membership.effective_from,
            )?;
            if let Some(to_raw) = &membership.effective_to {
                let to = parse_iso_date(PROVIDERS_FILE, line, "offices[].effective_to", to_raw)?;
                if from >= to {
                    return Err(invalid(
                        PROVIDERS_FILE,
                        line,
                        "offices[].effective_from must be strictly before effective_to",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_operatories(rows: &[OperatoryRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(OPERATORIES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            OPERATORIES_FILE,
            line,
            "office_source_id",
            &row.office_source_id,
        )?;
        require_trimmed_non_blank(OPERATORIES_FILE, line, "name", &row.name)?;
        require_enum(
            OPERATORIES_FILE,
            line,
            "kind",
            &row.kind,
            VALID_OPERATORY_KINDS,
        )?;
        if let Some(terminated) = &row.terminated_on {
            parse_iso_date(OPERATORIES_FILE, line, "terminated_on", terminated)?;
        }
    }
    Ok(())
}

fn validate_patients(rows: &[PatientRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PATIENTS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(PATIENTS_FILE, line, "first_name", &row.first_name)?;
        require_trimmed_non_blank(PATIENTS_FILE, line, "last_name", &row.last_name)?;
        require_trimmed_non_blank(
            PATIENTS_FILE,
            line,
            "home_office_source_id",
            &row.home_office_source_id,
        )?;
        if let Some(preferred) = &row.preferred_name {
            require_trimmed_non_blank(PATIENTS_FILE, line, "preferred_name", preferred)?;
        }
        if let Some(birth_date) = &row.birth_date {
            parse_iso_date(PATIENTS_FILE, line, "birth_date", birth_date)?;
        }
        if let Some(sex) = &row.sex {
            require_enum(PATIENTS_FILE, line, "sex", sex, VALID_SEX_VALUES)?;
        }
        if let Some(language) = &row.language
            && (!(2..=3).contains(&language.len())
                || !language.bytes().all(|byte| byte.is_ascii_lowercase()))
        {
            return Err(invalid(
                PATIENTS_FILE,
                line,
                "language must be 2 or 3 lowercase ASCII letters",
            ));
        }
        if let Some(provider_id) = &row.provider_of_record_source_id {
            require_trimmed_non_blank(
                PATIENTS_FILE,
                line,
                "provider_of_record_source_id",
                provider_id,
            )?;
        }
        if let Some(chart_number) = &row.chart_number {
            require_trimmed_non_blank(PATIENTS_FILE, line, "chart_number", chart_number)?;
        }
        for extra in &row.additional_external_ids {
            require_trimmed_non_blank(
                PATIENTS_FILE,
                line,
                "additional_external_ids[].entity_type",
                &extra.entity_type,
            )?;
            require_trimmed_non_blank(
                PATIENTS_FILE,
                line,
                "additional_external_ids[].raw_value",
                &extra.raw_value,
            )?;
        }
    }
    Ok(())
}

fn validate_responsible_parties(rows: &[ResponsiblePartyRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(
            RESPONSIBLE_PARTIES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            RESPONSIBLE_PARTIES_FILE,
            line,
            "guarantor_patient_source_id",
            &row.guarantor_patient_source_id,
        )?;
        if let Some(from) = &row.effective_from {
            parse_iso_date(RESPONSIBLE_PARTIES_FILE, line, "effective_from", from)?;
        }
    }
    Ok(())
}

fn validate_appointment_types(rows: &[AppointmentTypeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(APPOINTMENT_TYPES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(APPOINTMENT_TYPES_FILE, line, "name", &row.name)?;
        require_trimmed_non_blank(APPOINTMENT_TYPES_FILE, line, "color", &row.color)?;
        if let Some(role) = &row.provider_role {
            require_enum(
                APPOINTMENT_TYPES_FILE,
                line,
                "provider_role",
                role,
                VALID_PROVIDER_ROLES,
            )?;
        }
        if let Some(code) = &row.procedure_code {
            require_trimmed_non_blank(APPOINTMENT_TYPES_FILE, line, "procedure_code", code)?;
        }
        for operatory_id in &row.operatory_source_ids {
            require_trimmed_non_blank(
                APPOINTMENT_TYPES_FILE,
                line,
                "operatory_source_ids[]",
                operatory_id,
            )?;
        }
    }
    Ok(())
}

fn validate_availability_rules(rows: &[AvailabilityRuleRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(
            AVAILABILITY_RULES_FILE,
            line,
            "office_source_id",
            &row.office_source_id,
        )?;
        let start = parse_iso_time(
            AVAILABILITY_RULES_FILE,
            line,
            "start_local",
            &row.start_local,
        )?;
        let end = parse_iso_time(AVAILABILITY_RULES_FILE, line, "end_local", &row.end_local)?;
        if start >= end {
            return Err(invalid(
                AVAILABILITY_RULES_FILE,
                line,
                "start_local must be strictly before end_local",
            ));
        }
        match row.kind.as_str() {
            "working_hours" => {
                if row.provider_source_id.is_some() && row.operatory_source_id.is_some() {
                    return Err(invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "working_hours may set at most one of provider_source_id or operatory_source_id",
                    ));
                }
                let weekday = row.weekday.ok_or_else(|| {
                    invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "working_hours requires weekday",
                    )
                })?;
                if !(0..=6).contains(&weekday) {
                    return Err(invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "weekday must be between 0 and 6",
                    ));
                }
                let effective_from_raw = row.effective_from.as_deref().ok_or_else(|| {
                    invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "working_hours requires effective_from",
                    )
                })?;
                let effective_from = parse_iso_date(
                    AVAILABILITY_RULES_FILE,
                    line,
                    "effective_from",
                    effective_from_raw,
                )?;
                if let Some(effective_to_raw) = &row.effective_to {
                    let effective_to = parse_iso_date(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "effective_to",
                        effective_to_raw,
                    )?;
                    if effective_from >= effective_to {
                        return Err(invalid(
                            AVAILABILITY_RULES_FILE,
                            line,
                            "effective_from must be strictly before effective_to",
                        ));
                    }
                }
                let repeat_weeks = row.repeat_weeks.unwrap_or(1);
                if !(1..=8).contains(&repeat_weeks) {
                    return Err(invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "repeat_weeks must be between 1 and 8",
                    ));
                }
                if repeat_weeks > 1 {
                    let from_weekday = i64::from(
                        chrono::Datelike::weekday(&effective_from).num_days_from_sunday(),
                    );
                    if from_weekday != weekday {
                        return Err(invalid(
                            AVAILABILITY_RULES_FILE,
                            line,
                            "when repeat_weeks > 1, effective_from weekday must match weekday",
                        ));
                    }
                }
            }
            "blockout" => {
                let date_raw = row.date.as_deref().ok_or_else(|| {
                    invalid(AVAILABILITY_RULES_FILE, line, "blockout requires date")
                })?;
                parse_iso_date(AVAILABILITY_RULES_FILE, line, "date", date_raw)?;
                if row.operatory_source_id.is_none() {
                    return Err(invalid(
                        AVAILABILITY_RULES_FILE,
                        line,
                        "blockout requires operatory_source_id",
                    ));
                }
            }
            other => {
                return Err(invalid(
                    AVAILABILITY_RULES_FILE,
                    line,
                    &format!("invalid kind: {other} (expected working_hours or blockout)"),
                ));
            }
        }
    }
    Ok(())
}

fn validate_appointments(rows: &[AppointmentRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(APPOINTMENTS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            APPOINTMENTS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            APPOINTMENTS_FILE,
            line,
            "office_source_id",
            &row.office_source_id,
        )?;
        parse_iso_local_datetime(APPOINTMENTS_FILE, line, "starts_local", &row.starts_local)?;
        if row.duration_minutes <= 0 {
            return Err(invalid(
                APPOINTMENTS_FILE,
                line,
                "duration_minutes must be > 0",
            ));
        }
        require_enum(
            APPOINTMENTS_FILE,
            line,
            "status",
            &row.status,
            VALID_APPOINTMENT_STATUSES,
        )?;
        require_enum(
            APPOINTMENTS_FILE,
            line,
            "confirmation",
            &row.confirmation,
            VALID_APPOINTMENT_CONFIRMATIONS,
        )?;
        require_enum(
            APPOINTMENTS_FILE,
            line,
            "flow",
            &row.flow,
            VALID_APPOINTMENT_FLOWS,
        )?;
        for segment in &row.provider_segments {
            require_enum(
                APPOINTMENTS_FILE,
                line,
                "provider_segments[].role",
                &segment.role,
                VALID_PROVIDER_ROLES,
            )?;
            require_trimmed_non_blank(
                APPOINTMENTS_FILE,
                line,
                "provider_segments[].provider_source_id",
                &segment.provider_source_id,
            )?;
            if segment.offset_minutes < 0 || segment.duration_minutes <= 0 {
                return Err(invalid(
                    APPOINTMENTS_FILE,
                    line,
                    "provider segment offset_minutes must be >= 0 and duration_minutes > 0",
                ));
            }
            if segment.offset_minutes + segment.duration_minutes > row.duration_minutes {
                return Err(invalid(
                    APPOINTMENTS_FILE,
                    line,
                    "provider segment exceeds appointment duration_minutes",
                ));
            }
        }
        if row.events.is_empty() {
            return Err(invalid(
                APPOINTMENTS_FILE,
                line,
                "events must contain at least one event",
            ));
        }
        for event in &row.events {
            require_enum(
                APPOINTMENTS_FILE,
                line,
                "events[].type",
                &event.event_type,
                VALID_EVENT_TYPES,
            )?;
            parse_utc_timestamp(
                APPOINTMENTS_FILE,
                line,
                "events[].occurred_at",
                &event.occurred_at,
            )?;
        }
    }
    Ok(())
}

fn validate_completed_procedures(rows: &[CompletedProcedureRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(COMPLETED_PROCEDURES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            COMPLETED_PROCEDURES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            COMPLETED_PROCEDURES_FILE,
            line,
            "office_source_id",
            &row.office_source_id,
        )?;
        require_trimmed_non_blank(
            COMPLETED_PROCEDURES_FILE,
            line,
            "provider_source_id",
            &row.provider_source_id,
        )?;
        require_trimmed_non_blank(COMPLETED_PROCEDURES_FILE, line, "code", &row.code)?;
        parse_iso_date(
            COMPLETED_PROCEDURES_FILE,
            line,
            "service_date",
            &row.service_date,
        )?;
        if let Some(material) = &row.material {
            require_enum(
                COMPLETED_PROCEDURES_FILE,
                line,
                "material",
                material,
                VALID_MATERIALS,
            )?;
        }
        if let Some(alloy) = &row.alloy {
            require_enum(
                COMPLETED_PROCEDURES_FILE,
                line,
                "alloy",
                alloy,
                VALID_ALLOYS,
            )?;
            let allowed = matches!(
                row.material.as_deref(),
                Some("gold" | "porcelain_fused_to_metal")
            );
            if !allowed {
                return Err(invalid(
                    COMPLETED_PROCEDURES_FILE,
                    line,
                    "alloy is only allowed when material is gold or porcelain_fused_to_metal",
                ));
            }
        }
    }
    Ok(())
}

fn validate_opening_balances(rows: &[OpeningBalanceRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(OPENING_BALANCES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            OPENING_BALANCES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
    }
    Ok(())
}

fn validate_historical_ledger_lines(
    rows: &[HistoricalLedgerLineRow],
    manifest_cutoff: Option<&str>,
) -> Result<(), BundleError> {
    let cutoff = match manifest_cutoff {
        Some(raw) => Some(parse_iso_date(MANIFEST_FILE, None, "cutoff_on", raw)?),
        None => None,
    };
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(
            HISTORICAL_LEDGER_LINES_FILE,
            line,
            "source_id",
            &row.source_id,
        )?;
        require_trimmed_non_blank(
            HISTORICAL_LEDGER_LINES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        let occurred = parse_iso_date(
            HISTORICAL_LEDGER_LINES_FILE,
            line,
            "occurred_on",
            &row.occurred_on,
        )?;
        if let Some(cutoff_date) = cutoff
            && occurred > cutoff_date
        {
            return Err(invalid(
                HISTORICAL_LEDGER_LINES_FILE,
                line,
                &format!(
                    "occurred_on {} must be on or before manifest cutoff_on {}",
                    row.occurred_on,
                    cutoff_date.format("%Y-%m-%d")
                ),
            ));
        }
        let one_sided = (row.debit_cents > 0 && row.credit_cents == 0)
            || (row.credit_cents > 0 && row.debit_cents == 0);
        if !one_sided {
            return Err(invalid(
                HISTORICAL_LEDGER_LINES_FILE,
                line,
                "historical ledger line must have either debit_cents > 0 or credit_cents > 0 (not both or neither)",
            ));
        }
    }
    Ok(())
}

fn validate_historical_claims(rows: &[HistoricalClaimRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(HISTORICAL_CLAIMS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            HISTORICAL_CLAIMS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            HISTORICAL_CLAIMS_FILE,
            line,
            "carrier_name",
            &row.carrier_name,
        )?;
        parse_iso_date(
            HISTORICAL_CLAIMS_FILE,
            line,
            "service_date",
            &row.service_date,
        )?;
        if let Some(submitted) = &row.submitted_on {
            parse_iso_date(HISTORICAL_CLAIMS_FILE, line, "submitted_on", submitted)?;
        }
        require_trimmed_non_blank(HISTORICAL_CLAIMS_FILE, line, "status", &row.status)?;
        if row.billed_cents < 0 || row.paid_cents < 0 || row.patient_cents < 0 {
            return Err(invalid(
                HISTORICAL_CLAIMS_FILE,
                line,
                "claim amounts must be >= 0",
            ));
        }
        if let Some(note) = &row.note {
            require_trimmed_non_blank(HISTORICAL_CLAIMS_FILE, line, "note", note)?;
        }
    }
    Ok(())
}

fn validate_recall_types(rows: &[RecallTypeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(RECALL_TYPES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(RECALL_TYPES_FILE, line, "name", &row.name)?;
        for code in &row.trigger_codes {
            require_trimmed_non_blank(RECALL_TYPES_FILE, line, "trigger_codes[]", code)?;
        }
    }
    Ok(())
}

fn validate_patient_recalls(rows: &[PatientRecallRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PATIENT_RECALLS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            PATIENT_RECALLS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            PATIENT_RECALLS_FILE,
            line,
            "recall_type_source_id",
            &row.recall_type_source_id,
        )?;
        match (row.disabled, &row.disabled_reason) {
            (true, Some(reason)) => {
                require_trimmed_non_blank(PATIENT_RECALLS_FILE, line, "disabled_reason", reason)?;
            }
            (true, None) => {
                return Err(invalid(
                    PATIENT_RECALLS_FILE,
                    line,
                    "disabled_reason is required when disabled is true",
                ));
            }
            (false, Some(_)) => {
                return Err(invalid(
                    PATIENT_RECALLS_FILE,
                    line,
                    "disabled_reason must be null or omitted when disabled is false",
                ));
            }
            (false, None) => {}
        }
    }
    Ok(())
}

fn validate_insurance_carriers(rows: &[InsuranceCarrierRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(INSURANCE_CARRIERS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(INSURANCE_CARRIERS_FILE, line, "name", &row.name)?;
    }
    Ok(())
}

fn validate_insurance_plans(rows: &[InsurancePlanRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(INSURANCE_PLANS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            INSURANCE_PLANS_FILE,
            line,
            "carrier_source_id",
            &row.carrier_source_id,
        )?;
        require_trimmed_non_blank(INSURANCE_PLANS_FILE, line, "name", &row.name)?;
        require_enum(
            INSURANCE_PLANS_FILE,
            line,
            "deductible_kind",
            &row.deductible_kind,
            VALID_DEDUCTIBLE_KINDS,
        )?;
        match (row.deductible_kind.as_str(), row.deductible_cents) {
            ("amount", Some(cents)) if cents >= 0 => {}
            ("amount", _) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "deductible_cents must be >= 0 when deductible_kind is 'amount'",
                ));
            }
            (_, None) => {}
            (_, Some(_)) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "deductible_cents must be null unless deductible_kind is 'amount'",
                ));
            }
        }
        require_enum(
            INSURANCE_PLANS_FILE,
            line,
            "coinsurance_kind",
            &row.coinsurance_kind,
            VALID_COINSURANCE_KINDS,
        )?;
        match (row.coinsurance_kind.as_str(), row.coinsurance_percent) {
            ("percent", Some(pct)) if (0..=100).contains(&pct) => {}
            ("percent", _) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "coinsurance_percent must be 0..=100 when coinsurance_kind is 'percent'",
                ));
            }
            (_, None) => {}
            (_, Some(_)) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "coinsurance_percent must be null unless coinsurance_kind is 'percent'",
                ));
            }
        }
        require_enum(
            INSURANCE_PLANS_FILE,
            line,
            "annual_max_kind",
            &row.annual_max_kind,
            VALID_ANNUAL_MAX_KINDS,
        )?;
        match (row.annual_max_kind.as_str(), row.annual_max_cents) {
            ("amount", Some(cents)) if cents >= 0 => {}
            ("amount", _) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "annual_max_cents must be >= 0 when annual_max_kind is 'amount'",
                ));
            }
            (_, None) => {}
            (_, Some(_)) => {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "annual_max_cents must be null unless annual_max_kind is 'amount'",
                ));
            }
        }
        if let Some(family_cents) = row.family_annual_max_cents
            && family_cents < 0
        {
            return Err(invalid(
                INSURANCE_PLANS_FILE,
                line,
                "family_annual_max_cents must be >= 0",
            ));
        }
        if !(1..=12).contains(&row.benefit_year_start_month) {
            return Err(invalid(
                INSURANCE_PLANS_FILE,
                line,
                "benefit_year_start_month must be between 1 and 12",
            ));
        }
        require_enum(
            INSURANCE_PLANS_FILE,
            line,
            "plan_kind",
            &row.plan_kind,
            VALID_PLAN_KINDS,
        )?;
        if let Some(capitation) = row.monthly_capitation_cents {
            if row.plan_kind != "dhmo" {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "monthly_capitation_cents is only valid when plan_kind is 'dhmo'",
                ));
            }
            if capitation < 0 {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "monthly_capitation_cents must be >= 0",
                ));
            }
        }
        for limit in &row.frequency_limits {
            require_enum(
                INSURANCE_PLANS_FILE,
                line,
                "frequency_limits[].category",
                &limit.category,
                VALID_FREQUENCY_CATEGORIES,
            )?;
            if limit.max_count < 1 {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "frequency_limits[].max_count must be >= 1",
                ));
            }
            if limit.window_months < 1 {
                return Err(invalid(
                    INSURANCE_PLANS_FILE,
                    line,
                    "frequency_limits[].window_months must be >= 1",
                ));
            }
        }
    }
    Ok(())
}

fn validate_patient_coverages(rows: &[PatientCoverageRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PATIENT_COVERAGES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            PATIENT_COVERAGES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(
            PATIENT_COVERAGES_FILE,
            line,
            "insurance_plan_source_id",
            &row.insurance_plan_source_id,
        )?;
        require_trimmed_non_blank(
            PATIENT_COVERAGES_FILE,
            line,
            "subscriber_patient_source_id",
            &row.subscriber_patient_source_id,
        )?;
        require_enum(
            PATIENT_COVERAGES_FILE,
            line,
            "subscriber_relationship",
            &row.subscriber_relationship,
            VALID_SUBSCRIBER_RELATIONSHIPS,
        )?;
        if let Some(member_id) = &row.member_id {
            require_trimmed_non_blank(PATIENT_COVERAGES_FILE, line, "member_id", member_id)?;
        }
        if let Some(group_number) = &row.group_number {
            require_trimmed_non_blank(PATIENT_COVERAGES_FILE, line, "group_number", group_number)?;
        }
        require_enum(
            PATIENT_COVERAGES_FILE,
            line,
            "ordinal",
            &row.ordinal,
            VALID_COVERAGE_ORDINALS,
        )?;
        let from = parse_iso_date(
            PATIENT_COVERAGES_FILE,
            line,
            "effective_from",
            &row.effective_from,
        )?;
        if let Some(effective_to) = &row.effective_to {
            let to = parse_iso_date(PATIENT_COVERAGES_FILE, line, "effective_to", effective_to)?;
            if to <= from {
                return Err(invalid(
                    PATIENT_COVERAGES_FILE,
                    line,
                    "effective_to must be after effective_from",
                ));
            }
        }
        for adjustment in &row.accumulator_adjustments {
            require_enum(
                PATIENT_COVERAGES_FILE,
                line,
                "accumulator_adjustments[].scope",
                &adjustment.scope,
                VALID_ACCUMULATOR_SCOPES,
            )?;
            parse_iso_date(
                PATIENT_COVERAGES_FILE,
                line,
                "accumulator_adjustments[].benefit_year_start",
                &adjustment.benefit_year_start,
            )?;
            if adjustment.used_cents < 0 {
                return Err(invalid(
                    PATIENT_COVERAGES_FILE,
                    line,
                    "accumulator_adjustments[].used_cents must be >= 0",
                ));
            }
            require_trimmed_non_blank(
                PATIENT_COVERAGES_FILE,
                line,
                "accumulator_adjustments[].source",
                &adjustment.source,
            )?;
            if let Some(note) = &adjustment.note {
                require_trimmed_non_blank(
                    PATIENT_COVERAGES_FILE,
                    line,
                    "accumulator_adjustments[].note",
                    note,
                )?;
            }
        }
    }
    Ok(())
}

fn validate_plans(rows: &[TreatmentPlanRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(TREATMENT_PLANS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            TREATMENT_PLANS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_trimmed_non_blank(TREATMENT_PLANS_FILE, line, "label", &row.label)?;
        if row.items.is_empty() {
            return Err(invalid(
                TREATMENT_PLANS_FILE,
                line,
                "treatment plan must contain at least one item",
            ));
        }
        for item in &row.items {
            require_trimmed_non_blank(
                TREATMENT_PLANS_FILE,
                line,
                "items[].source_id",
                &item.source_id,
            )?;
            require_trimmed_non_blank(TREATMENT_PLANS_FILE, line, "items[].code", &item.code)?;
            if item.phase < 1 {
                return Err(invalid(
                    TREATMENT_PLANS_FILE,
                    line,
                    "items[].phase must be >= 1",
                ));
            }
            require_enum(
                TREATMENT_PLANS_FILE,
                line,
                "items[].status",
                &item.status,
                VALID_PLAN_ITEM_STATUSES,
            )?;
            if let Some(material) = &item.material {
                require_enum(
                    TREATMENT_PLANS_FILE,
                    line,
                    "items[].material",
                    material,
                    VALID_MATERIALS,
                )?;
            }
            if let Some(alloy) = &item.alloy {
                require_enum(
                    TREATMENT_PLANS_FILE,
                    line,
                    "items[].alloy",
                    alloy,
                    VALID_ALLOYS,
                )?;
                if !matches!(
                    item.material.as_deref(),
                    Some("gold" | "porcelain_fused_to_metal")
                ) {
                    return Err(invalid(
                        TREATMENT_PLANS_FILE,
                        line,
                        "items[].alloy requires material 'gold' or 'porcelain_fused_to_metal'",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_clinical_notes(rows: &[ClinicalNoteRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(CLINICAL_NOTES_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            CLINICAL_NOTES_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_enum(
            CLINICAL_NOTES_FILE,
            line,
            "kind",
            &row.kind,
            VALID_CLINICAL_NOTE_KINDS,
        )?;
        if row.body.trim().is_empty() {
            return Err(invalid(CLINICAL_NOTES_FILE, line, "body must be non-blank"));
        }
        if let Some(authored_at) = &row.authored_at {
            parse_utc_timestamp(CLINICAL_NOTES_FILE, line, "authored_at", authored_at)?;
        }
        if let Some(author) = &row.author_name {
            require_trimmed_non_blank(CLINICAL_NOTES_FILE, line, "author_name", author)?;
        }
    }
    Ok(())
}

fn validate_perio_exams(rows: &[PerioExamRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(PERIO_EXAMS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            PERIO_EXAMS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        parse_iso_date(PERIO_EXAMS_FILE, line, "exam_on", &row.exam_on)?;
        if row.readings.is_empty() {
            return Err(invalid(
                PERIO_EXAMS_FILE,
                line,
                "perio exam must contain at least one reading",
            ));
        }
        for reading in &row.readings {
            if !(1..=32).contains(&reading.tooth) {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].tooth must be between 1 and 32",
                ));
            }
            require_enum(
                PERIO_EXAMS_FILE,
                line,
                "readings[].site",
                &reading.site,
                VALID_PERIO_SITES,
            )?;
            if let Some(depth) = reading.depth_mm
                && !(0..=15).contains(&depth)
            {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].depth_mm must be 0..=15",
                ));
            }
            if let Some(recession) = reading.recession_mm
                && !(-15..=15).contains(&recession)
            {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].recession_mm must be -15..=15",
                ));
            }
            if let Some(mobility) = reading.mobility
                && !(0..=3).contains(&mobility)
            {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].mobility must be 0..=3",
                ));
            }
            if let Some(furcation) = reading.furcation
                && !(0..=3).contains(&furcation)
            {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].furcation must be 0..=3",
                ));
            }
            if let Some(mgj) = reading.mgj_mm
                && !(0..=15).contains(&mgj)
            {
                return Err(invalid(
                    PERIO_EXAMS_FILE,
                    line,
                    "readings[].mgj_mm must be 0..=15",
                ));
            }
        }
    }
    Ok(())
}

fn validate_documents(rows: &[DocumentRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(DOCUMENTS_FILE, line, "source_id", &row.source_id)?;
        require_trimmed_non_blank(
            DOCUMENTS_FILE,
            line,
            "patient_source_id",
            &row.patient_source_id,
        )?;
        require_enum(
            DOCUMENTS_FILE,
            line,
            "kind",
            &row.kind,
            VALID_DOCUMENT_KINDS,
        )?;
        require_trimmed_non_blank(DOCUMENTS_FILE, line, "media_type", &row.media_type)?;
        require_trimmed_non_blank(DOCUMENTS_FILE, line, "relative_path", &row.relative_path)?;
        if row.relative_path.starts_with('/')
            || row
                .relative_path
                .split('/')
                .any(|part| part == ".." || part.is_empty())
        {
            return Err(invalid(
                DOCUMENTS_FILE,
                line,
                "relative_path must be a safe relative path without leading / or ..",
            ));
        }
        if row.checksum.len() != 64
            || !row
                .checksum
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(invalid(
                DOCUMENTS_FILE,
                line,
                "checksum must be 64 lowercase hex characters",
            ));
        }
        if let Some(acquired_on) = &row.acquired_on {
            parse_iso_date(DOCUMENTS_FILE, line, "acquired_on", acquired_on)?;
        }
        for tooth in &row.teeth {
            require_trimmed_non_blank(DOCUMENTS_FILE, line, "teeth[]", tooth)?;
        }
        if let Some(provider_id) = &row.provider_source_id {
            require_trimmed_non_blank(DOCUMENTS_FILE, line, "provider_source_id", provider_id)?;
        }
        if let Some(procedure_id) = &row.procedure_source_id {
            require_trimmed_non_blank(DOCUMENTS_FILE, line, "procedure_source_id", procedure_id)?;
        }
        if let Some(legacy_ref) = &row.legacy_reference {
            require_trimmed_non_blank(DOCUMENTS_FILE, line, "legacy_reference", legacy_ref)?;
        }
    }
    Ok(())
}

fn validate_reconciliation_totals(totals: &ReconciliationTotalsFile) -> Result<(), BundleError> {
    if totals.positive_ar_cents < 0 {
        return Err(invalid(
            RECONCILIATION_TOTALS_FILE,
            None,
            "positive_ar_cents must be >= 0",
        ));
    }
    if totals.patient_credit_cents < 0 {
        return Err(invalid(
            RECONCILIATION_TOTALS_FILE,
            None,
            "patient_credit_cents must be >= 0",
        ));
    }
    if totals.net_ar_cents != totals.positive_ar_cents - totals.patient_credit_cents {
        return Err(invalid(
            RECONCILIATION_TOTALS_FILE,
            None,
            "net_ar_cents must equal positive_ar_cents - patient_credit_cents",
        ));
    }
    if totals.open_claim_billed_cents < 0 {
        return Err(invalid(
            RECONCILIATION_TOTALS_FILE,
            None,
            "open_claim_billed_cents must be >= 0",
        ));
    }
    let count_values = [
        ("active_patients", totals.counts.active_patients),
        ("responsible_parties", totals.counts.responsible_parties),
        ("active_coverages", totals.counts.active_coverages),
        (
            "future_scheduled_appointments",
            totals.counts.future_scheduled_appointments,
        ),
        ("open_claims", totals.counts.open_claims),
        (
            "active_treatment_plans",
            totals.counts.active_treatment_plans,
        ),
        ("perio_exams", totals.counts.perio_exams),
        ("documents", totals.counts.documents),
    ];
    for (field, value) in count_values {
        if value < 0 {
            return Err(invalid(
                RECONCILIATION_TOTALS_FILE,
                None,
                &format!("counts.{field} must be >= 0"),
            ));
        }
    }
    for row in &totals.account_balances {
        require_trimmed_non_blank(
            RECONCILIATION_TOTALS_FILE,
            None,
            "account_balances[].patient_source_id",
            &row.patient_source_id,
        )?;
    }
    for (category, count) in &totals.accounted_exceptions {
        if *count < 0 {
            return Err(invalid(
                RECONCILIATION_TOTALS_FILE,
                None,
                &format!("accounted_exceptions.{category} must be >= 0"),
            ));
        }
    }
    Ok(())
}

fn validate_exceptions(rows: &[ImportException]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let line = Some(index + 1);
        require_trimmed_non_blank(EXCEPTIONS_FILE, line, "category", &row.category)?;
        require_trimmed_non_blank(EXCEPTIONS_FILE, line, "source_table", &row.source_table)?;
        require_trimmed_non_blank(EXCEPTIONS_FILE, line, "reason", &row.reason)?;
    }
    Ok(())
}

fn is_valid_slug(value: &str) -> bool {
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !matches!(first, b'a'..=b'z' | b'0'..=b'9') {
        return false;
    }
    bytes.all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

fn require_trimmed_non_blank(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<(), BundleError> {
    if value.trim().is_empty() || value != value.trim() {
        return Err(invalid(
            file,
            line,
            &format!("{field} must be non-blank and trimmed"),
        ));
    }
    Ok(())
}

fn require_enum(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
    allowed: &[&str],
) -> Result<(), BundleError> {
    if !allowed.contains(&value) {
        return Err(invalid(
            file,
            line,
            &format!("{field} has invalid value '{value}'"),
        ));
    }
    Ok(())
}

pub(crate) fn parse_iso_date(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveDate, BundleError> {
    if value.len() != 10 {
        return Err(invalid(
            file,
            line,
            &format!("{field} must be YYYY-MM-DD (got '{value}')"),
        ));
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| {
        invalid(
            file,
            line,
            &format!("{field} is not a valid YYYY-MM-DD date (got '{value}')"),
        )
    })
}

pub(crate) fn parse_iso_time(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveTime, BundleError> {
    if value.len() != 8 {
        return Err(invalid(
            file,
            line,
            &format!("{field} must be HH:MM:SS (got '{value}')"),
        ));
    }
    NaiveTime::parse_from_str(value, "%H:%M:%S").map_err(|_| {
        invalid(
            file,
            line,
            &format!("{field} is not a valid HH:MM:SS time (got '{value}')"),
        )
    })
}

pub(crate) fn parse_iso_local_datetime(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveDateTime, BundleError> {
    if value.len() != 19 {
        return Err(invalid(
            file,
            line,
            &format!("{field} must be YYYY-MM-DDTHH:MM:SS (got '{value}')"),
        ));
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").map_err(|_| {
        invalid(
            file,
            line,
            &format!("{field} is not a valid local datetime (got '{value}')"),
        )
    })
}

pub(crate) fn parse_utc_timestamp(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<DateTime<Utc>, BundleError> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| {
            invalid(
                file,
                line,
                &format!("{field} must be a valid RFC3339/ISO-8601 UTC timestamp (got '{value}')"),
            )
        })
}

fn invalid(file: &str, line: Option<usize>, detail: &str) -> BundleError {
    BundleError::InvalidField {
        file: file.to_string(),
        line,
        detail: detail.to_string(),
    }
}
