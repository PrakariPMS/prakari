use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::de::DeserializeOwned;

use crate::bundle_import::types::*;
use crate::local_time;
use crate::patients::Sex;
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

pub(crate) fn normalize_sex(raw: Option<&str>) -> Option<&'static str> {
    match raw {
        Some("female" | "F") => Some(Sex::Female.as_str()),
        Some("male" | "M") => Some(Sex::Male.as_str()),
        Some("other" | "X") => Some(Sex::Other.as_str()),
        Some("U") | None => None,
        Some(_) => None,
    }
}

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

fn load_stream<T: DeserializeOwned>(
    bundle_dir: &Path,
    file: &str,
    manifest: &BundleManifest,
    validate: fn(&[T]) -> Result<(), BundleError>,
) -> Result<Vec<T>, BundleError> {
    let rows = read_optional_jsonl(bundle_dir, file, manifest)?;
    validate(&rows)?;
    Ok(rows)
}

pub(crate) fn load_and_validate(
    bundle_dir: &Path,
    now_utc: DateTime<Utc>,
) -> Result<ValidatedBundle, BundleError> {
    let manifest_path = bundle_dir.join(MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Err(BundleError::MissingManifest(manifest_path));
    }
    let manifest: BundleManifest = parse_json_file(MANIFEST_FILE, &fs::read(&manifest_path)?)?;
    validate_manifest(&manifest)?;
    check_directory_files(bundle_dir, &manifest)?;

    let practice_bytes = read_and_verify_file(bundle_dir, PRACTICE_FILE, &manifest, true)?;
    let practice: PracticeFile = parse_json_file(PRACTICE_FILE, &practice_bytes)?;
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

    let procedure_codes = load_stream(
        bundle_dir,
        PROCEDURE_CODES_FILE,
        &manifest,
        validate_procedure_codes,
    )?;
    let fee_schedules = load_stream(
        bundle_dir,
        FEE_SCHEDULES_FILE,
        &manifest,
        validate_fee_schedules,
    )?;
    let fees = load_stream(bundle_dir, FEES_FILE, &manifest, validate_fees)?;
    let providers = load_stream(bundle_dir, PROVIDERS_FILE, &manifest, validate_providers)?;
    let operatories = load_stream(
        bundle_dir,
        OPERATORIES_FILE,
        &manifest,
        validate_operatories,
    )?;
    let patients = load_stream(bundle_dir, PATIENTS_FILE, &manifest, validate_patients)?;
    if manifest.format_version < FORMAT_VERSION_V2 {
        reject_v2_practice_fields(&practice)?;
        for (index, row) in procedure_codes.iter().enumerate() {
            if row.coverage_category.is_some() {
                return Err(RowCheck::row(PROCEDURE_CODES_FILE, index)
                    .fail("coverage_category requires format_version 2"));
            }
        }
        for (index, row) in providers.iter().enumerate() {
            if row.fee_schedule_source_id.is_some() {
                return Err(RowCheck::row(PROVIDERS_FILE, index)
                    .fail("fee_schedule_source_id requires format_version 2"));
            }
        }
        for (index, row) in patients.iter().enumerate() {
            if row.fee_schedule_override_source_id.is_some() {
                return Err(RowCheck::row(PATIENTS_FILE, index)
                    .fail("fee_schedule_override_source_id requires format_version 2"));
            }
        }
    }
    let responsible_parties = load_stream(
        bundle_dir,
        RESPONSIBLE_PARTIES_FILE,
        &manifest,
        validate_responsible_parties,
    )?;
    let insurance_carriers = load_stream(
        bundle_dir,
        INSURANCE_CARRIERS_FILE,
        &manifest,
        validate_insurance_carriers,
    )?;
    let insurance_plans = load_stream(
        bundle_dir,
        INSURANCE_PLANS_FILE,
        &manifest,
        validate_insurance_plans,
    )?;
    let patient_coverages = load_stream(
        bundle_dir,
        PATIENT_COVERAGES_FILE,
        &manifest,
        validate_patient_coverages,
    )?;
    let appointment_types = load_stream(
        bundle_dir,
        APPOINTMENT_TYPES_FILE,
        &manifest,
        validate_appointment_types,
    )?;
    let availability_rules = load_stream(
        bundle_dir,
        AVAILABILITY_RULES_FILE,
        &manifest,
        validate_availability_rules,
    )?;
    let appointments = load_stream(
        bundle_dir,
        APPOINTMENTS_FILE,
        &manifest,
        validate_appointments,
    )?;
    let completed_procedures = load_stream(
        bundle_dir,
        COMPLETED_PROCEDURES_FILE,
        &manifest,
        validate_completed_procedures,
    )?;
    if manifest.format_version < FORMAT_VERSION_V2 {
        for (index, row) in completed_procedures.iter().enumerate() {
            if row.fee_cents.is_some() {
                return Err(RowCheck::row(COMPLETED_PROCEDURES_FILE, index)
                    .fail("fee_cents requires format_version 2"));
            }
            if row.appointment_source_id.is_some() {
                return Err(RowCheck::row(COMPLETED_PROCEDURES_FILE, index)
                    .fail("appointment_source_id requires format_version 2"));
            }
        }
    }
    let plans = load_stream(bundle_dir, TREATMENT_PLANS_FILE, &manifest, validate_plans)?;
    let clinical_notes = load_stream(
        bundle_dir,
        CLINICAL_NOTES_FILE,
        &manifest,
        validate_clinical_notes,
    )?;
    let perio_exams = load_stream(
        bundle_dir,
        PERIO_EXAMS_FILE,
        &manifest,
        validate_perio_exams,
    )?;
    let documents = load_stream(bundle_dir, DOCUMENTS_FILE, &manifest, validate_documents)?;
    let opening_balances = load_stream(
        bundle_dir,
        OPENING_BALANCES_FILE,
        &manifest,
        validate_opening_balances,
    )?;
    let historical_ledger_lines: Vec<HistoricalLedgerLineRow> =
        read_optional_jsonl(bundle_dir, HISTORICAL_LEDGER_LINES_FILE, &manifest)?;
    validate_historical_ledger_lines(&historical_ledger_lines, manifest.cutoff_on.as_deref())?;
    let historical_claims = load_stream(
        bundle_dir,
        HISTORICAL_CLAIMS_FILE,
        &manifest,
        validate_historical_claims,
    )?;
    let recall_types = load_stream(
        bundle_dir,
        RECALL_TYPES_FILE,
        &manifest,
        validate_recall_types,
    )?;
    let patient_recalls = load_stream(
        bundle_dir,
        PATIENT_RECALLS_FILE,
        &manifest,
        validate_patient_recalls,
    )?;
    let exceptions = load_stream(bundle_dir, EXCEPTIONS_FILE, &manifest, validate_exceptions)?;

    let reconciliation_totals = if manifest.files.contains_key(RECONCILIATION_TOTALS_FILE) {
        let bytes = read_and_verify_file(bundle_dir, RECONCILIATION_TOTALS_FILE, &manifest, false)?;
        let totals: ReconciliationTotalsFile = parse_json_file(RECONCILIATION_TOTALS_FILE, &bytes)?;
        validate_reconciliation_totals(&totals)?;
        Some(totals)
    } else {
        None
    };

    Ok(ValidatedBundle {
        manifest,
        practice,
        procedure_codes,
        fee_schedules,
        fees,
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

fn parse_json_file<T: DeserializeOwned>(file: &str, bytes: &[u8]) -> Result<T, BundleError> {
    serde_json::from_slice(bytes).map_err(|failure| RowCheck::file(file).fail(failure.to_string()))
}

fn validate_manifest(manifest: &BundleManifest) -> Result<(), BundleError> {
    let check = RowCheck::file(MANIFEST_FILE);
    let known_files = match manifest.format_version {
        FORMAT_VERSION => KNOWN_MANIFEST_FILES,
        FORMAT_VERSION_V2 => KNOWN_MANIFEST_FILES_V2,
        other => return Err(BundleError::UnsupportedFormatVersion(other)),
    };
    if !is_valid_slug(&manifest.source_system) {
        return Err(check.fail("source_system must match ^[a-z0-9][a-z0-9_-]*$"));
    }
    check.non_blank("source_version", &manifest.source_version)?;
    check.utc_timestamp("exported_at", &manifest.exported_at)?;

    if !manifest.files.contains_key(PRACTICE_FILE) {
        return Err(BundleError::MissingFile(PRACTICE_FILE.to_string()));
    }
    for (name, entry) in &manifest.files {
        if !known_files.contains(&name.as_str()) {
            return Err(BundleError::UnknownManifestFile(name.clone()));
        }
        check.hex64(&format!("files.{name}.sha256"), &entry.sha256)?;
    }
    require_single_row(manifest, PRACTICE_FILE)?;
    if manifest.files.contains_key(RECONCILIATION_TOTALS_FILE) {
        require_single_row(manifest, RECONCILIATION_TOTALS_FILE)?;
    }
    Ok(())
}

fn require_single_row(manifest: &BundleManifest, file: &str) -> Result<(), BundleError> {
    let expected = manifest.files[file].rows;
    if expected != 1 {
        return Err(BundleError::RowCountMismatch {
            file: file.to_string(),
            expected,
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
    let text = String::from_utf8(bytes).map_err(|failure| {
        RowCheck::file(name).fail(format!("file is not valid UTF-8: {failure}"))
    })?;
    let mut rows = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let check = RowCheck::row(name, index);
        if raw_line.trim().is_empty() {
            return Err(check.fail("blank lines are not allowed in NDJSON streams"));
        }
        let parsed: T =
            serde_json::from_str(raw_line).map_err(|failure| check.fail(failure.to_string()))?;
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

fn reject_v2_practice_fields(practice: &PracticeFile) -> Result<(), BundleError> {
    let check = RowCheck::file(PRACTICE_FILE);
    if practice.default_fee_schedule_source_id.is_some() {
        return Err(check.fail("default_fee_schedule_source_id requires format_version 2"));
    }
    for office in &practice.offices {
        if office.default_fee_schedule_source_id.is_some() {
            return Err(
                check.fail("offices[].default_fee_schedule_source_id requires format_version 2"),
            );
        }
    }
    Ok(())
}

fn validate_practice(practice: &PracticeFile) -> Result<(), BundleError> {
    let check = RowCheck::file(PRACTICE_FILE);
    check.non_blank("name", &practice.name)?;
    check.opt_non_blank(
        "default_fee_schedule_source_id",
        practice.default_fee_schedule_source_id.as_deref(),
    )?;
    local_time::parse_zone(&practice.timezone)
        .map_err(|_| BundleError::UnknownTimezone(practice.timezone.clone()))?;
    if practice.buildings.is_empty() {
        return Err(check.fail("buildings must contain at least one building"));
    }
    if practice.offices.is_empty() {
        return Err(check.fail("offices must contain at least one office"));
    }
    let mut building_ids = BTreeSet::new();
    for building in &practice.buildings {
        check.non_blank("buildings[].source_id", &building.source_id)?;
        if !building_ids.insert(building.source_id.as_str()) {
            return Err(check.fail(format!(
                "duplicate building source_id: {}",
                building.source_id
            )));
        }
        local_time::parse_zone(&building.timezone)
            .map_err(|_| BundleError::UnknownTimezone(building.timezone.clone()))?;
    }
    let mut office_ids = BTreeSet::new();
    for office in &practice.offices {
        check.non_blank("offices[].source_id", &office.source_id)?;
        check.non_blank("offices[].name", &office.name)?;
        check.opt_non_blank(
            "offices[].default_fee_schedule_source_id",
            office.default_fee_schedule_source_id.as_deref(),
        )?;
        if !office_ids.insert(office.source_id.as_str()) {
            return Err(check.fail(format!("duplicate office source_id: {}", office.source_id)));
        }
        if !building_ids.contains(office.building_source_id.as_str()) {
            return Err(check.fail(format!(
                "office {} references unknown building_source_id {}",
                office.source_id, office.building_source_id
            )));
        }
    }
    Ok(())
}

fn validate_procedure_codes(rows: &[ProcedureCodeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PROCEDURE_CODES_FILE, index);
        check.non_blank("code", &row.code)?;
        check.non_blank("description", &row.description)?;
        check.opt_enum(
            "chart_effect",
            row.chart_effect.as_deref(),
            VALID_CHART_EFFECTS,
        )?;
        check.opt_enum(
            "coverage_category",
            row.coverage_category.as_deref(),
            prakari_rules::money::COVERAGE_CATEGORIES,
        )?;
    }
    Ok(())
}

fn validate_fee_schedules(rows: &[FeeScheduleRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(FEE_SCHEDULES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("name", &row.name)?;
    }
    Ok(())
}

fn validate_fees(rows: &[FeeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(FEES_FILE, index);
        check.non_blank("fee_schedule_source_id", &row.fee_schedule_source_id)?;
        check.non_blank("code", &row.code)?;
        check.opt_non_blank("office_source_id", row.office_source_id.as_deref())?;
        check.opt_non_blank("provider_source_id", row.provider_source_id.as_deref())?;
        check.iso_date("effective_from", &row.effective_from)?;
        if let Some(amount_cents) = row.amount_cents {
            check.non_negative("amount_cents", amount_cents)?;
        }
    }
    Ok(())
}

fn validate_providers(rows: &[ProviderRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PROVIDERS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("name", &row.name)?;
        check.opt_enum("role", row.role.as_deref(), VALID_PROVIDER_ROLES)?;
        check.opt_iso_date("terminated_on", row.terminated_on.as_deref())?;
        check.opt_non_blank(
            "fee_schedule_source_id",
            row.fee_schedule_source_id.as_deref(),
        )?;
        for membership in &row.offices {
            check.non_blank("offices[].office_source_id", &membership.office_source_id)?;
            check.date_range(
                "offices[].effective_from",
                &membership.effective_from,
                "offices[].effective_to",
                membership.effective_to.as_deref(),
                "offices[].effective_from must be strictly before effective_to",
            )?;
        }
    }
    Ok(())
}

fn validate_operatories(rows: &[OperatoryRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(OPERATORIES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("office_source_id", &row.office_source_id)?;
        check.non_blank("name", &row.name)?;
        check.enum_val("kind", &row.kind, VALID_OPERATORY_KINDS)?;
        check.opt_iso_date("terminated_on", row.terminated_on.as_deref())?;
    }
    Ok(())
}

fn validate_patients(rows: &[PatientRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PATIENTS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("first_name", &row.first_name)?;
        check.non_blank("last_name", &row.last_name)?;
        check.non_blank("home_office_source_id", &row.home_office_source_id)?;
        check.opt_non_blank("preferred_name", row.preferred_name.as_deref())?;
        check.opt_iso_date("birth_date", row.birth_date.as_deref())?;
        check.opt_enum("sex", row.sex.as_deref(), VALID_SEX_VALUES)?;
        if let Some(language) = &row.language
            && (!(2..=3).contains(&language.len())
                || !language.bytes().all(|byte| byte.is_ascii_lowercase()))
        {
            return Err(check.fail("language must be 2 or 3 lowercase ASCII letters"));
        }
        check.opt_non_blank(
            "provider_of_record_source_id",
            row.provider_of_record_source_id.as_deref(),
        )?;
        check.opt_non_blank("chart_number", row.chart_number.as_deref())?;
        check.opt_non_blank(
            "fee_schedule_override_source_id",
            row.fee_schedule_override_source_id.as_deref(),
        )?;
        for extra in &row.additional_external_ids {
            check.non_blank("additional_external_ids[].entity_type", &extra.entity_type)?;
            check.non_blank("additional_external_ids[].raw_value", &extra.raw_value)?;
        }
    }
    Ok(())
}

fn validate_responsible_parties(rows: &[ResponsiblePartyRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(RESPONSIBLE_PARTIES_FILE, index);
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank(
            "guarantor_patient_source_id",
            &row.guarantor_patient_source_id,
        )?;
        check.opt_iso_date("effective_from", row.effective_from.as_deref())?;
    }
    Ok(())
}

fn validate_appointment_types(rows: &[AppointmentTypeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(APPOINTMENT_TYPES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("name", &row.name)?;
        check.non_blank("color", &row.color)?;
        check.opt_enum(
            "provider_role",
            row.provider_role.as_deref(),
            VALID_PROVIDER_ROLES,
        )?;
        check.opt_non_blank("procedure_code", row.procedure_code.as_deref())?;
        check.all_non_blank("operatory_source_ids[]", &row.operatory_source_ids)?;
    }
    Ok(())
}

fn validate_availability_rules(rows: &[AvailabilityRuleRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(AVAILABILITY_RULES_FILE, index);
        check.non_blank("office_source_id", &row.office_source_id)?;
        let start = check.iso_time("start_local", &row.start_local)?;
        let end = check.iso_time("end_local", &row.end_local)?;
        if start >= end {
            return Err(check.fail("start_local must be strictly before end_local"));
        }
        match row.kind.as_str() {
            "working_hours" => validate_working_hours_rule(check, row)?,
            "blockout" => validate_blockout_rule(check, row)?,
            other => {
                return Err(check.fail(format!(
                    "invalid kind: {other} (expected working_hours or blockout)"
                )));
            }
        }
    }
    Ok(())
}

fn validate_working_hours_rule(
    check: RowCheck<'_>,
    row: &AvailabilityRuleRow,
) -> Result<(), BundleError> {
    if row.provider_source_id.is_some() && row.operatory_source_id.is_some() {
        return Err(check.fail(
            "working_hours may set at most one of provider_source_id or operatory_source_id",
        ));
    }
    let weekday = row
        .weekday
        .ok_or_else(|| check.fail("working_hours requires weekday"))?;
    if !(0..=6).contains(&weekday) {
        return Err(check.fail("weekday must be between 0 and 6"));
    }
    let effective_from_raw = row
        .effective_from
        .as_deref()
        .ok_or_else(|| check.fail("working_hours requires effective_from"))?;
    let effective_from = check.date_range(
        "effective_from",
        effective_from_raw,
        "effective_to",
        row.effective_to.as_deref(),
        "effective_from must be strictly before effective_to",
    )?;
    let repeat_weeks = row.repeat_weeks.unwrap_or(1);
    if !(1..=8).contains(&repeat_weeks) {
        return Err(check.fail("repeat_weeks must be between 1 and 8"));
    }
    if repeat_weeks > 1 {
        let from_weekday =
            i64::from(chrono::Datelike::weekday(&effective_from).num_days_from_sunday());
        if from_weekday != weekday {
            return Err(
                check.fail("when repeat_weeks > 1, effective_from weekday must match weekday")
            );
        }
    }
    Ok(())
}

fn validate_blockout_rule(
    check: RowCheck<'_>,
    row: &AvailabilityRuleRow,
) -> Result<(), BundleError> {
    let date_raw = row
        .date
        .as_deref()
        .ok_or_else(|| check.fail("blockout requires date"))?;
    check.iso_date("date", date_raw)?;
    if row.operatory_source_id.is_none() {
        return Err(check.fail("blockout requires operatory_source_id"));
    }
    Ok(())
}

fn validate_appointments(rows: &[AppointmentRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(APPOINTMENTS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("office_source_id", &row.office_source_id)?;
        check.local_datetime("starts_local", &row.starts_local)?;
        if row.duration_minutes <= 0 {
            return Err(check.fail("duration_minutes must be > 0"));
        }
        check.enum_val("status", &row.status, VALID_APPOINTMENT_STATUSES)?;
        check.enum_val(
            "confirmation",
            &row.confirmation,
            VALID_APPOINTMENT_CONFIRMATIONS,
        )?;
        check.enum_val("flow", &row.flow, VALID_APPOINTMENT_FLOWS)?;
        for segment in &row.provider_segments {
            validate_provider_segment(check, row.duration_minutes, segment)?;
        }
        if row.events.is_empty() {
            return Err(check.fail("events must contain at least one event"));
        }
        for event in &row.events {
            check.enum_val("events[].type", &event.event_type, VALID_EVENT_TYPES)?;
            check.utc_timestamp("events[].occurred_at", &event.occurred_at)?;
        }
    }
    Ok(())
}

fn validate_provider_segment(
    check: RowCheck<'_>,
    appointment_duration: i64,
    segment: &ProviderSegmentRow,
) -> Result<(), BundleError> {
    check.enum_val(
        "provider_segments[].role",
        &segment.role,
        VALID_PROVIDER_ROLES,
    )?;
    check.non_blank(
        "provider_segments[].provider_source_id",
        &segment.provider_source_id,
    )?;
    if segment.offset_minutes < 0 || segment.duration_minutes <= 0 {
        return Err(
            check.fail("provider segment offset_minutes must be >= 0 and duration_minutes > 0")
        );
    }
    if segment.offset_minutes + segment.duration_minutes > appointment_duration {
        return Err(check.fail("provider segment exceeds appointment duration_minutes"));
    }
    Ok(())
}

fn validate_completed_procedures(rows: &[CompletedProcedureRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(COMPLETED_PROCEDURES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("office_source_id", &row.office_source_id)?;
        check.non_blank("provider_source_id", &row.provider_source_id)?;
        check.non_blank("code", &row.code)?;
        check.iso_date("service_date", &row.service_date)?;
        check.opt_material_and_alloy(
            "material",
            row.material.as_deref(),
            "alloy",
            row.alloy.as_deref(),
            "alloy is only allowed when material is gold or porcelain_fused_to_metal",
        )?;
        if let Some(fee_cents) = row.fee_cents {
            check.non_negative("fee_cents", fee_cents)?;
        }
        check.opt_non_blank(
            "appointment_source_id",
            row.appointment_source_id.as_deref(),
        )?;
    }
    Ok(())
}

fn validate_opening_balances(rows: &[OpeningBalanceRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(OPENING_BALANCES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
    }
    Ok(())
}

fn validate_historical_ledger_lines(
    rows: &[HistoricalLedgerLineRow],
    manifest_cutoff: Option<&str>,
) -> Result<(), BundleError> {
    let cutoff = RowCheck::file(MANIFEST_FILE).opt_iso_date("cutoff_on", manifest_cutoff)?;
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(HISTORICAL_LEDGER_LINES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        let occurred = check.iso_date("occurred_on", &row.occurred_on)?;
        if let Some(cutoff_date) = cutoff
            && occurred > cutoff_date
        {
            return Err(check.fail(format!(
                "occurred_on {} must be on or before manifest cutoff_on {}",
                row.occurred_on,
                cutoff_date.format("%Y-%m-%d")
            )));
        }
        let one_sided = (row.debit_cents > 0 && row.credit_cents == 0)
            || (row.credit_cents > 0 && row.debit_cents == 0);
        if !one_sided {
            return Err(check.fail(
                "historical ledger line must have either debit_cents > 0 or credit_cents > 0 (not both or neither)",
            ));
        }
        if let Some(kind) = row.kind.as_deref()
            && crate::journal::HistoricalLineKind::parse(kind).is_none()
        {
            return Err(check.fail(format!("unknown historical ledger line kind {kind:?}")));
        }
        if let Some(provider_source_id) = row.provider_source_id.as_deref() {
            check.non_blank("provider_source_id", provider_source_id)?;
        }
    }
    Ok(())
}

fn validate_historical_claims(rows: &[HistoricalClaimRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(HISTORICAL_CLAIMS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("carrier_name", &row.carrier_name)?;
        check.iso_date("service_date", &row.service_date)?;
        check.opt_iso_date("submitted_on", row.submitted_on.as_deref())?;
        check.non_blank("status", &row.status)?;
        if row.billed_cents < 0 || row.paid_cents < 0 || row.patient_cents < 0 {
            return Err(check.fail("claim amounts must be >= 0"));
        }
        check.opt_non_blank("note", row.note.as_deref())?;
    }
    Ok(())
}

fn validate_recall_types(rows: &[RecallTypeRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(RECALL_TYPES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("name", &row.name)?;
        check.all_non_blank("trigger_codes[]", &row.trigger_codes)?;
    }
    Ok(())
}

fn validate_patient_recalls(rows: &[PatientRecallRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PATIENT_RECALLS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("recall_type_source_id", &row.recall_type_source_id)?;
        match (row.disabled, &row.disabled_reason) {
            (true, Some(reason)) => check.non_blank("disabled_reason", reason)?,
            (true, None) => {
                return Err(check.fail("disabled_reason is required when disabled is true"));
            }
            (false, Some(_)) => {
                return Err(
                    check.fail("disabled_reason must be null or omitted when disabled is false")
                );
            }
            (false, None) => {}
        }
    }
    Ok(())
}

fn validate_insurance_carriers(rows: &[InsuranceCarrierRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(INSURANCE_CARRIERS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("name", &row.name)?;
    }
    Ok(())
}

fn validate_insurance_plans(rows: &[InsurancePlanRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(INSURANCE_PLANS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("carrier_source_id", &row.carrier_source_id)?;
        check.non_blank("name", &row.name)?;
        check.opt_non_blank(
            "fee_schedule_source_id",
            row.fee_schedule_source_id.as_deref(),
        )?;
        check.opt_non_blank(
            "allowed_fee_schedule_source_id",
            row.allowed_fee_schedule_source_id.as_deref(),
        )?;
        check.kind_amount(
            "deductible_kind",
            &row.deductible_kind,
            VALID_DEDUCTIBLE_KINDS,
            "amount",
            "deductible_cents",
            row.deductible_cents,
            None,
        )?;
        check.kind_amount(
            "coinsurance_kind",
            &row.coinsurance_kind,
            VALID_COINSURANCE_KINDS,
            "percent",
            "coinsurance_percent",
            row.coinsurance_percent,
            Some(100),
        )?;
        check.kind_amount(
            "annual_max_kind",
            &row.annual_max_kind,
            VALID_ANNUAL_MAX_KINDS,
            "amount",
            "annual_max_cents",
            row.annual_max_cents,
            None,
        )?;
        if let Some(family_cents) = row.family_annual_max_cents {
            check.non_negative("family_annual_max_cents", family_cents)?;
        }
        if !(1..=12).contains(&row.benefit_year_start_month) {
            return Err(check.fail("benefit_year_start_month must be between 1 and 12"));
        }
        check.enum_val("plan_kind", &row.plan_kind, VALID_PLAN_KINDS)?;
        if let Some(capitation) = row.monthly_capitation_cents {
            if row.plan_kind != "dhmo" {
                return Err(
                    check.fail("monthly_capitation_cents is only valid when plan_kind is 'dhmo'")
                );
            }
            check.non_negative("monthly_capitation_cents", capitation)?;
        }
        for limit in &row.frequency_limits {
            validate_frequency_limit(check, limit)?;
        }
        for rule in &row.category_coinsurance {
            validate_category_coinsurance(check, rule)?;
        }
    }
    Ok(())
}

fn validate_category_coinsurance(
    check: RowCheck<'_>,
    rule: &PlanCategoryCoinsuranceRow,
) -> Result<(), BundleError> {
    check.enum_val(
        "category_coinsurance[].category",
        &rule.category,
        prakari_rules::money::COVERAGE_CATEGORIES,
    )?;
    if !(0..=100).contains(&rule.coinsurance_percent) {
        return Err(check.fail("category_coinsurance[].coinsurance_percent must be 0..=100"));
    }
    Ok(())
}

fn validate_frequency_limit(
    check: RowCheck<'_>,
    limit: &PlanFrequencyLimitRow,
) -> Result<(), BundleError> {
    check.enum_val(
        "frequency_limits[].category",
        &limit.category,
        VALID_FREQUENCY_CATEGORIES,
    )?;
    if limit.max_count < 1 {
        return Err(check.fail("frequency_limits[].max_count must be >= 1"));
    }
    if limit.window_months < 1 {
        return Err(check.fail("frequency_limits[].window_months must be >= 1"));
    }
    Ok(())
}

fn validate_patient_coverages(rows: &[PatientCoverageRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PATIENT_COVERAGES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("insurance_plan_source_id", &row.insurance_plan_source_id)?;
        check.non_blank(
            "subscriber_patient_source_id",
            &row.subscriber_patient_source_id,
        )?;
        check.enum_val(
            "subscriber_relationship",
            &row.subscriber_relationship,
            VALID_SUBSCRIBER_RELATIONSHIPS,
        )?;
        check.opt_non_blank("member_id", row.member_id.as_deref())?;
        check.opt_non_blank("group_number", row.group_number.as_deref())?;
        check.enum_val("ordinal", &row.ordinal, VALID_COVERAGE_ORDINALS)?;
        check.date_range(
            "effective_from",
            &row.effective_from,
            "effective_to",
            row.effective_to.as_deref(),
            "effective_to must be after effective_from",
        )?;
        for adjustment in &row.accumulator_adjustments {
            validate_accumulator_adjustment(check, adjustment)?;
        }
    }
    Ok(())
}

fn validate_accumulator_adjustment(
    check: RowCheck<'_>,
    adjustment: &BenefitAccumulatorAdjustmentRow,
) -> Result<(), BundleError> {
    check.enum_val(
        "accumulator_adjustments[].scope",
        &adjustment.scope,
        VALID_ACCUMULATOR_SCOPES,
    )?;
    check.iso_date(
        "accumulator_adjustments[].benefit_year_start",
        &adjustment.benefit_year_start,
    )?;
    check.non_negative(
        "accumulator_adjustments[].used_cents",
        adjustment.used_cents,
    )?;
    check.non_blank("accumulator_adjustments[].source", &adjustment.source)?;
    check.opt_non_blank("accumulator_adjustments[].note", adjustment.note.as_deref())
}

fn validate_plans(rows: &[TreatmentPlanRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(TREATMENT_PLANS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.non_blank("label", &row.label)?;
        check.opt_iso_date("presented_on", row.presented_on.as_deref())?;
        if row.items.is_empty() {
            return Err(check.fail("treatment plan must contain at least one item"));
        }
        for item in &row.items {
            validate_plan_item(check, item)?;
        }
    }
    Ok(())
}

fn validate_plan_item(check: RowCheck<'_>, item: &TreatmentPlanItemRow) -> Result<(), BundleError> {
    check.non_blank("items[].source_id", &item.source_id)?;
    check.non_blank("items[].code", &item.code)?;
    if item.phase < 1 {
        return Err(check.fail("items[].phase must be >= 1"));
    }
    check.enum_val("items[].status", &item.status, VALID_PLAN_ITEM_STATUSES)?;
    check.opt_iso_date("items[].presented_on", item.presented_on.as_deref())?;
    check.opt_material_and_alloy(
        "items[].material",
        item.material.as_deref(),
        "items[].alloy",
        item.alloy.as_deref(),
        "items[].alloy requires material 'gold' or 'porcelain_fused_to_metal'",
    )?;
    check.opt_non_blank(
        "items[].appointment_source_id",
        item.appointment_source_id.as_deref(),
    )
}

fn validate_clinical_notes(rows: &[ClinicalNoteRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(CLINICAL_NOTES_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.enum_val("kind", &row.kind, VALID_CLINICAL_NOTE_KINDS)?;
        if row.body.trim().is_empty() {
            return Err(check.fail("body must be non-blank"));
        }
        check.opt_utc_timestamp("authored_at", row.authored_at.as_deref())?;
        check.opt_non_blank("author_name", row.author_name.as_deref())?;
    }
    Ok(())
}

fn validate_perio_exams(rows: &[PerioExamRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(PERIO_EXAMS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.iso_date("exam_on", &row.exam_on)?;
        if row.readings.is_empty() {
            return Err(check.fail("perio exam must contain at least one reading"));
        }
        for reading in &row.readings {
            validate_perio_reading(check, reading)?;
        }
    }
    Ok(())
}

fn validate_perio_reading(
    check: RowCheck<'_>,
    reading: &PerioReadingRow,
) -> Result<(), BundleError> {
    if !(1..=32).contains(&reading.tooth) {
        return Err(check.fail("readings[].tooth must be between 1 and 32"));
    }
    check.enum_val("readings[].site", &reading.site, VALID_PERIO_SITES)?;
    check.opt_range("readings[].depth_mm", reading.depth_mm, 0, 15)?;
    check.opt_range("readings[].recession_mm", reading.recession_mm, -15, 15)?;
    check.opt_range("readings[].mobility", reading.mobility, 0, 3)?;
    check.opt_range("readings[].furcation", reading.furcation, 0, 3)?;
    check.opt_range("readings[].mgj_mm", reading.mgj_mm, 0, 15)
}

fn validate_documents(rows: &[DocumentRow]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(DOCUMENTS_FILE, index);
        check.non_blank("source_id", &row.source_id)?;
        check.non_blank("patient_source_id", &row.patient_source_id)?;
        check.enum_val("kind", &row.kind, VALID_DOCUMENT_KINDS)?;
        check.non_blank("media_type", &row.media_type)?;
        check.non_blank("relative_path", &row.relative_path)?;
        if row.relative_path.starts_with('/')
            || row
                .relative_path
                .split('/')
                .any(|part| part == ".." || part.is_empty())
        {
            return Err(
                check.fail("relative_path must be a safe relative path without leading / or ..")
            );
        }
        check.hex64("checksum", &row.checksum)?;
        check.opt_iso_date("acquired_on", row.acquired_on.as_deref())?;
        check.all_non_blank("teeth[]", &row.teeth)?;
        check.opt_non_blank("provider_source_id", row.provider_source_id.as_deref())?;
        check.opt_non_blank("procedure_source_id", row.procedure_source_id.as_deref())?;
        check.opt_non_blank("legacy_reference", row.legacy_reference.as_deref())?;
    }
    Ok(())
}

fn validate_reconciliation_totals(totals: &ReconciliationTotalsFile) -> Result<(), BundleError> {
    let check = RowCheck::file(RECONCILIATION_TOTALS_FILE);
    check.non_negative("positive_ar_cents", totals.positive_ar_cents)?;
    check.non_negative("patient_credit_cents", totals.patient_credit_cents)?;
    if totals.net_ar_cents != totals.positive_ar_cents - totals.patient_credit_cents {
        return Err(check.fail("net_ar_cents must equal positive_ar_cents - patient_credit_cents"));
    }
    check.non_negative("open_claim_billed_cents", totals.open_claim_billed_cents)?;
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
        check.non_negative(&format!("counts.{field}"), value)?;
    }
    for row in &totals.account_balances {
        check.non_blank(
            "account_balances[].patient_source_id",
            &row.patient_source_id,
        )?;
    }
    for (category, count) in &totals.accounted_exceptions {
        check.non_negative(&format!("accounted_exceptions.{category}"), *count)?;
    }
    Ok(())
}

fn validate_exceptions(rows: &[ImportException]) -> Result<(), BundleError> {
    for (index, row) in rows.iter().enumerate() {
        let check = RowCheck::row(EXCEPTIONS_FILE, index);
        check.non_blank("category", &row.category)?;
        check.non_blank("source_table", &row.source_table)?;
        check.non_blank("reason", &row.reason)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct RowCheck<'a> {
    file: &'a str,
    line: Option<usize>,
}

impl<'a> RowCheck<'a> {
    fn file(file: &'a str) -> Self {
        Self { file, line: None }
    }

    fn row(file: &'a str, index: usize) -> Self {
        Self {
            file,
            line: Some(index + 1),
        }
    }

    fn fail(self, detail: impl Into<String>) -> BundleError {
        BundleError::InvalidField {
            file: self.file.to_string(),
            line: self.line,
            detail: detail.into(),
        }
    }

    fn non_blank(self, field: &str, value: &str) -> Result<(), BundleError> {
        if value.trim().is_empty() || value != value.trim() {
            return Err(self.fail(format!("{field} must be non-blank and trimmed")));
        }
        Ok(())
    }

    fn opt_non_blank(self, field: &str, value: Option<&str>) -> Result<(), BundleError> {
        if let Some(value) = value {
            self.non_blank(field, value)?;
        }
        Ok(())
    }

    fn all_non_blank(self, field: &str, values: &[String]) -> Result<(), BundleError> {
        for value in values {
            self.non_blank(field, value)?;
        }
        Ok(())
    }

    fn enum_val(self, field: &str, value: &str, allowed: &[&str]) -> Result<(), BundleError> {
        if !allowed.contains(&value) {
            return Err(self.fail(format!("{field} has invalid value '{value}'")));
        }
        Ok(())
    }

    fn opt_enum(
        self,
        field: &str,
        value: Option<&str>,
        allowed: &[&str],
    ) -> Result<(), BundleError> {
        if let Some(value) = value {
            self.enum_val(field, value, allowed)?;
        }
        Ok(())
    }

    fn iso_date(self, field: &str, value: &str) -> Result<NaiveDate, BundleError> {
        parse_iso_date(self.file, self.line, field, value)
    }

    fn opt_iso_date(
        self,
        field: &str,
        value: Option<&str>,
    ) -> Result<Option<NaiveDate>, BundleError> {
        value.map(|raw| self.iso_date(field, raw)).transpose()
    }

    fn iso_time(self, field: &str, value: &str) -> Result<NaiveTime, BundleError> {
        parse_iso_time(self.file, self.line, field, value)
    }

    fn local_datetime(self, field: &str, value: &str) -> Result<NaiveDateTime, BundleError> {
        parse_iso_local_datetime(self.file, self.line, field, value)
    }

    fn utc_timestamp(self, field: &str, value: &str) -> Result<DateTime<Utc>, BundleError> {
        parse_utc_timestamp(self.file, self.line, field, value)
    }

    fn opt_utc_timestamp(self, field: &str, value: Option<&str>) -> Result<(), BundleError> {
        if let Some(value) = value {
            self.utc_timestamp(field, value)?;
        }
        Ok(())
    }

    fn date_range(
        self,
        from_field: &str,
        from_raw: &str,
        to_field: &str,
        to_raw: Option<&str>,
        order_err: &str,
    ) -> Result<NaiveDate, BundleError> {
        let from = self.iso_date(from_field, from_raw)?;
        if let Some(to_str) = to_raw {
            let to = self.iso_date(to_field, to_str)?;
            if from >= to {
                return Err(self.fail(order_err));
            }
        }
        Ok(from)
    }

    fn non_negative(self, field: &str, value: i64) -> Result<(), BundleError> {
        if value < 0 {
            return Err(self.fail(format!("{field} must be >= 0")));
        }
        Ok(())
    }

    fn opt_range(
        self,
        field: &str,
        value: Option<i64>,
        min: i64,
        max: i64,
    ) -> Result<(), BundleError> {
        if let Some(value) = value
            && !(min..=max).contains(&value)
        {
            return Err(self.fail(format!("{field} must be {min}..={max}")));
        }
        Ok(())
    }

    fn hex64(self, field: &str, value: &str) -> Result<(), BundleError> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(self.fail(format!("{field} must be 64 lowercase hex characters")));
        }
        Ok(())
    }

    fn opt_material_and_alloy(
        self,
        material_field: &str,
        material: Option<&str>,
        alloy_field: &str,
        alloy: Option<&str>,
        alloy_err: &str,
    ) -> Result<(), BundleError> {
        self.opt_enum(material_field, material, VALID_MATERIALS)?;
        if let Some(alloy) = alloy {
            self.enum_val(alloy_field, alloy, VALID_ALLOYS)?;
            if !matches!(material, Some("gold" | "porcelain_fused_to_metal")) {
                return Err(self.fail(alloy_err));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn kind_amount(
        self,
        kind_field: &str,
        kind: &str,
        allowed_kinds: &[&str],
        active_kind: &str,
        value_field: &str,
        value: Option<i64>,
        max: Option<i64>,
    ) -> Result<(), BundleError> {
        self.enum_val(kind_field, kind, allowed_kinds)?;
        if kind == active_kind {
            let valid = match (value, max) {
                (Some(v), Some(hi)) => (0..=hi).contains(&v),
                (Some(v), None) => v >= 0,
                (None, _) => false,
            };
            if !valid {
                let range = match max {
                    Some(hi) => format!("0..={hi}"),
                    None => ">= 0".to_string(),
                };
                return Err(self.fail(format!(
                    "{value_field} must be {range} when {kind_field} is '{active_kind}'"
                )));
            }
        } else if value.is_some() {
            return Err(self.fail(format!(
                "{value_field} must be null unless {kind_field} is '{active_kind}'"
            )));
        }
        Ok(())
    }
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

pub(crate) fn parse_iso_date(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveDate, BundleError> {
    let check = RowCheck { file, line };
    if value.len() != 10 {
        return Err(check.fail(format!("{field} must be YYYY-MM-DD (got '{value}')")));
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| {
        check.fail(format!(
            "{field} is not a valid YYYY-MM-DD date (got '{value}')"
        ))
    })
}

pub(crate) fn parse_iso_time(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveTime, BundleError> {
    let check = RowCheck { file, line };
    if value.len() != 8 {
        return Err(check.fail(format!("{field} must be HH:MM:SS (got '{value}')")));
    }
    NaiveTime::parse_from_str(value, "%H:%M:%S").map_err(|_| {
        check.fail(format!(
            "{field} is not a valid HH:MM:SS time (got '{value}')"
        ))
    })
}

pub(crate) fn parse_iso_local_datetime(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<NaiveDateTime, BundleError> {
    let check = RowCheck { file, line };
    if value.len() != 19 {
        return Err(check.fail(format!(
            "{field} must be YYYY-MM-DDTHH:MM:SS (got '{value}')"
        )));
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").map_err(|_| {
        check.fail(format!(
            "{field} is not a valid local datetime (got '{value}')"
        ))
    })
}

pub(crate) fn parse_utc_timestamp(
    file: &str,
    line: Option<usize>,
    field: &str,
    value: &str,
) -> Result<DateTime<Utc>, BundleError> {
    let check = RowCheck { file, line };
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| {
            check.fail(format!(
                "{field} must be a valid RFC3339/ISO-8601 UTC timestamp (got '{value}')"
            ))
        })
}
