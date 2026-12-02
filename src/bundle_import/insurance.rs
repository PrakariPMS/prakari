use std::collections::BTreeSet;

use chrono::Datelike;
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::core_entities::{
    BundleOrganization, external_id_exists, lookup_external_id, lookup_patient_and_person,
};
use crate::bundle_import::types::*;
use crate::bundle_import::validate::parse_iso_date;
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::imports;
use crate::permissions::{Access, Permission};

const IMPORT_INSURANCE_CARRIERS: &str = "import_bundle_insurance_carriers";
const IMPORT_INSURANCE_PLANS: &str = "import_bundle_insurance_plans";
const IMPORT_PATIENT_COVERAGES: &str = "import_bundle_patient_coverages";

pub(crate) const ENTITY_CARRIER: &str = "carrier";
pub(crate) const ENTITY_INSURANCE_PLAN: &str = "insurance_plan";
pub(crate) const ENTITY_COVERAGE: &str = "coverage";

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub fn import_bundle_insurance_carriers(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    carriers: &[InsuranceCarrierRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_INSURANCE_CARRIERS,
        request,
        IMPORT,
        |db, command| {
            for row in carriers {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_CARRIER,
                    &row.source_id,
                )? {
                    summary.add(keys::INSURANCE_CARRIERS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "insurance_carrier".to_string(),
                        source_table: INSURANCE_CARRIERS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate carrier source_id skipped".to_string(),
                    });
                    continue;
                }
                let existing_id: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM carrier WHERE practice_id = ?1 AND name = ?2 COLLATE NOCASE",
                    params![&organization.practice_id, &row.name],
                    |result| result.get(0),
                )
                .optional()?;
                let carrier_id = match existing_id {
                    Some(id) => id,
                    None => {
                        let id = new_ulid(db)?;
                        db.conn().execute(
                            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
                            params![id, &organization.practice_id, &row.name],
                        )?;
                        id
                    }
                };
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_CARRIER,
                    &row.source_id,
                    &carrier_id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_INSURANCE_CARRIERS,
                    "carrier",
                    &carrier_id,
                    None,
                    command,
                )?;
                summary.add(keys::INSURANCE_CARRIERS, 1);
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_insurance_plans(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    plans: &[InsurancePlanRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_INSURANCE_PLANS,
        request,
        IMPORT,
        |db, command| {
            for row in plans {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_INSURANCE_PLAN,
                    &row.source_id,
                )? {
                    summary.add(keys::INSURANCE_PLANS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "insurance_plan".to_string(),
                        source_table: INSURANCE_PLANS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate insurance_plan source_id skipped".to_string(),
                    });
                    continue;
                }
                let Some(carrier_id) = lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_CARRIER,
                    &row.carrier_source_id,
                )?
                else {
                    summary.add(keys::INSURANCE_PLANS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "insurance_plan".to_string(),
                        source_table: INSURANCE_PLANS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("carrier {} not imported", row.carrier_source_id),
                    });
                    continue;
                };
                let plan_id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO insurance_plan \
                 (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
                  coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents, \
                  family_annual_max_cents, benefit_year_start_month, is_medicaid, plan_kind, \
                  monthly_capitation_cents) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        plan_id,
                        &organization.practice_id,
                        carrier_id,
                        &row.name,
                        &row.deductible_kind,
                        row.deductible_cents,
                        &row.coinsurance_kind,
                        row.coinsurance_percent,
                        &row.annual_max_kind,
                        row.annual_max_cents,
                        row.family_annual_max_cents,
                        row.benefit_year_start_month,
                        i64::from(row.is_medicaid),
                        &row.plan_kind,
                        row.monthly_capitation_cents,
                    ],
                )?;
                let mut seen_categories = BTreeSet::new();
                for limit in &row.frequency_limits {
                    if !seen_categories.insert(limit.category.as_str()) {
                        exceptions.push(ImportException {
                            category: "insurance_plan_frequency_limit".to_string(),
                            source_table: INSURANCE_PLANS_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "duplicate frequency limit category '{}' skipped",
                                limit.category
                            ),
                        });
                        continue;
                    }
                    db.conn().execute(
                        "INSERT INTO insurance_plan_frequency_limit \
                     (insurance_plan_id, category, max_count, window_months, same_tooth) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            plan_id,
                            &limit.category,
                            limit.max_count,
                            limit.window_months,
                            i64::from(limit.same_tooth),
                        ],
                    )?;
                    summary.add(keys::INSURANCE_PLAN_FREQUENCY_LIMITS, 1);
                }
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_INSURANCE_PLAN,
                    &row.source_id,
                    &plan_id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_INSURANCE_PLANS,
                    "insurance_plan",
                    &plan_id,
                    None,
                    command,
                )?;
                summary.add(keys::INSURANCE_PLANS, 1);
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_patient_coverages(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    coverages: &[PatientCoverageRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_PATIENT_COVERAGES,
        request,
        IMPORT,
        |db, command| {
            for row in coverages {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_COVERAGE,
                    &row.source_id,
                )? {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate coverage source_id skipped".to_string(),
                    });
                    continue;
                }
                let Some((patient_id, patient_person_id, chart_id)) =
                    lookup_patient_person_and_chart(
                        db,
                        &organization.source_system,
                        &row.patient_source_id,
                    )?
                else {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("patient {} not imported", row.patient_source_id),
                    });
                    continue;
                };
                let Some((_, subscriber_person_id)) = lookup_patient_and_person(
                    db,
                    &organization.source_system,
                    &row.subscriber_patient_source_id,
                )?
                else {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "subscriber patient {} not imported",
                            row.subscriber_patient_source_id
                        ),
                    });
                    continue;
                };
                if row.subscriber_relationship == "self"
                    && subscriber_person_id != patient_person_id
                {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "self subscriber relationship requires subscriber to match patient"
                            .to_string(),
                    });
                    continue;
                }
                let Some(plan_id) = lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_INSURANCE_PLAN,
                    &row.insurance_plan_source_id,
                )?
                else {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "insurance_plan {} not imported",
                            row.insurance_plan_source_id
                        ),
                    });
                    continue;
                };
                if coverage_interval_overlaps(
                    db,
                    &chart_id,
                    &row.ordinal,
                    &row.effective_from,
                    row.effective_to.as_deref(),
                )? {
                    summary.add(keys::PATIENT_COVERAGES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "coverage".to_string(),
                        source_table: PATIENT_COVERAGES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "overlapping {} coverage interval for patient {}",
                            row.ordinal, row.patient_source_id
                        ),
                    });
                    continue;
                }
                let coverage_id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO coverage \
                 (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
                  member_id, group_number, ordinal, effective_from, effective_to) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        coverage_id,
                        chart_id,
                        plan_id,
                        subscriber_person_id,
                        &row.subscriber_relationship,
                        row.member_id.as_deref(),
                        row.group_number.as_deref(),
                        &row.ordinal,
                        &row.effective_from,
                        row.effective_to.as_deref(),
                    ],
                )?;
                if !row.accumulator_adjustments.is_empty() {
                    let plan_caps = load_plan_caps(db, &plan_id)?;
                    for adjustment in &row.accumulator_adjustments {
                        let Ok(year_start) = parse_iso_date(
                            PATIENT_COVERAGES_FILE,
                            None,
                            "benefit_year_start",
                            &adjustment.benefit_year_start,
                        ) else {
                            continue;
                        };
                        if let Some(reason) =
                            validate_accumulator_against_plan(adjustment, year_start, &plan_caps)
                        {
                            exceptions.push(ImportException {
                                category: "benefit_accumulator_adjustment".to_string(),
                                source_table: PATIENT_COVERAGES_FILE.to_string(),
                                source_id: row.source_id.clone(),
                                reason,
                            });
                            continue;
                        }
                        let adjustment_id = new_ulid(db)?;
                        db.conn().execute(
                        "INSERT INTO benefit_accumulator_adjustment \
                         (id, coverage_id, scope, benefit_year_start, used_cents, source, note, \
                          recorded_at, recorded_by, command_id, position) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, \
                                 (SELECT COALESCE(MAX(position), 0) + 1 FROM benefit_accumulator_adjustment))",
                        params![
                            adjustment_id,
                            coverage_id,
                            &adjustment.scope,
                            &adjustment.benefit_year_start,
                            adjustment.used_cents,
                            &adjustment.source,
                            adjustment.note.as_deref(),
                            SqlInstant(db.now_utc()),
                            request.user_id,
                            command.id(),
                        ],
                    )?;
                        summary.add(keys::BENEFIT_ACCUMULATOR_ADJUSTMENTS, 1);
                    }
                }
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_COVERAGE,
                    &row.source_id,
                    &coverage_id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_PATIENT_COVERAGES,
                    "coverage",
                    &coverage_id,
                    Some(&patient_id),
                    command,
                )?;
                summary.add(keys::PATIENT_COVERAGES, 1);
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

struct PlanCaps {
    annual_max_kind: String,
    annual_max_cents: Option<i64>,
    family_annual_max_cents: Option<i64>,
    benefit_year_start_month: u32,
}

fn load_plan_caps(db: &Db, plan_id: &str) -> rusqlite::Result<PlanCaps> {
    db.conn().query_row(
        "SELECT annual_max_kind, annual_max_cents, family_annual_max_cents, \
                benefit_year_start_month \
         FROM insurance_plan WHERE id = ?1",
        [plan_id],
        |row| {
            Ok(PlanCaps {
                annual_max_kind: row.get(0)?,
                annual_max_cents: row.get(1)?,
                family_annual_max_cents: row.get(2)?,
                benefit_year_start_month: row.get::<_, i64>(3)? as u32,
            })
        },
    )
}

fn validate_accumulator_against_plan(
    adjustment: &BenefitAccumulatorAdjustmentRow,
    year_start: chrono::NaiveDate,
    caps: &PlanCaps,
) -> Option<String> {
    if year_start.day() != 1 || year_start.month() != caps.benefit_year_start_month {
        return Some(format!(
            "accumulator benefit_year_start {} does not align with plan benefit_year_start_month {}",
            adjustment.benefit_year_start, caps.benefit_year_start_month
        ));
    }
    match adjustment.scope.as_str() {
        "patient" if caps.annual_max_kind != "amount" || caps.annual_max_cents.is_none() => {
            Some("patient accumulator adjustment requires plan annual_max_cents".to_string())
        }
        "family" if caps.family_annual_max_cents.is_none() => {
            Some("family accumulator adjustment requires plan family_annual_max_cents".to_string())
        }
        _ => None,
    }
}

fn lookup_patient_person_and_chart(
    db: &Db,
    source: &str,
    patient_source_id: &str,
) -> rusqlite::Result<Option<(String, String, String)>> {
    db.conn()
        .prepare_cached(
            "SELECT patient.id, patient.person_id, chart.id \
             FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.source = ?1 \
               AND external_identifier.entity_type = 'patient' \
               AND external_identifier.raw_value = ?2",
        )?
        .query_row(params![source, patient_source_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()
}

fn coverage_interval_overlaps(
    db: &Db,
    chart_id: &str,
    ordinal: &str,
    effective_from: &str,
    effective_to: Option<&str>,
) -> rusqlite::Result<bool> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM coverage \
             WHERE chart_id = ?1 \
               AND ordinal = ?2 \
               AND effective_from < COALESCE(?4, '9999-12-31') \
               AND ?3 < COALESCE(effective_to, '9999-12-31') \
             LIMIT 1",
            params![chart_id, ordinal, effective_from, effective_to],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}
