use std::collections::BTreeSet;

use chrono::Datelike;
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::batch::{
    BatchCtx, BatchSpec, lookup_patient_and_person, lookup_patient_refs,
};
use crate::bundle_import::core_entities::{BundleOrganization, ENTITY_FEE_SCHEDULE};
use crate::bundle_import::types::*;
use crate::bundle_import::validate::parse_iso_date;
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};

const IMPORT_INSURANCE_CARRIERS: &str = "import_bundle_insurance_carriers";
const IMPORT_INSURANCE_PLANS: &str = "import_bundle_insurance_plans";
const IMPORT_PATIENT_COVERAGES: &str = "import_bundle_patient_coverages";

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub(crate) const ENTITY_CARRIER: &str = "carrier";
pub(crate) const ENTITY_INSURANCE_PLAN: &str = "insurance_plan";
pub(crate) const ENTITY_COVERAGE: &str = "coverage";

pub fn import_bundle_insurance_carriers(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    carriers: &[InsuranceCarrierRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_INSURANCE_CARRIERS,
        category: "insurance_carrier",
        source_table: INSURANCE_CARRIERS_FILE,
        skipped_key: keys::INSURANCE_CARRIERS_SKIPPED,
        imported_key: keys::INSURANCE_CARRIERS,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_INSURANCE_CARRIERS,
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
            for row in carriers {
                if ctx.skip_if_duplicate(ENTITY_CARRIER, &row.source_id, "carrier")? {
                    continue;
                }
                let existing_id: Option<String> = ctx
                    .db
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
                        let id = new_ulid(ctx.db)?;
                        ctx.db.conn().execute(
                            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
                            params![id, &organization.practice_id, &row.name],
                        )?;
                        id
                    }
                };
                ctx.finish_row(
                    Some((ENTITY_CARRIER, &row.source_id)),
                    "carrier",
                    &carrier_id,
                    None,
                )?;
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
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_INSURANCE_PLANS,
        category: "insurance_plan",
        source_table: INSURANCE_PLANS_FILE,
        skipped_key: keys::INSURANCE_PLANS_SKIPPED,
        imported_key: keys::INSURANCE_PLANS,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_INSURANCE_PLANS,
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
            for row in plans {
                import_one_insurance_plan(&mut ctx, row)?;
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

fn import_one_insurance_plan(
    ctx: &mut BatchCtx<'_>,
    row: &InsurancePlanRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_INSURANCE_PLAN, &row.source_id, "insurance_plan")? {
        return Ok(());
    }
    let Some(carrier_id) = ctx.require_ref(
        &row.source_id,
        ENTITY_CARRIER,
        &row.carrier_source_id,
        "carrier",
    )?
    else {
        return Ok(());
    };
    let fee_schedule_id =
        ctx.optional_ref(ENTITY_FEE_SCHEDULE, row.fee_schedule_source_id.as_deref())?;
    if let Some(source_sched) = row.fee_schedule_source_id.as_deref()
        && fee_schedule_id.is_none()
    {
        ctx.warn(
            &row.source_id,
            format!("unmapped fee_schedule_source_id {source_sched}"),
        );
    }
    let allowed_fee_schedule_id = ctx.optional_ref(
        ENTITY_FEE_SCHEDULE,
        row.allowed_fee_schedule_source_id.as_deref(),
    )?;
    if let Some(source_sched) = row.allowed_fee_schedule_source_id.as_deref()
        && allowed_fee_schedule_id.is_none()
    {
        ctx.warn(
            &row.source_id,
            format!("unmapped allowed_fee_schedule_source_id {source_sched}"),
        );
    }
    let plan_id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, fee_schedule_id, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents, \
          family_annual_max_cents, benefit_year_start_month, is_medicaid, plan_kind, \
          monthly_capitation_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            plan_id,
            &ctx.org.practice_id,
            carrier_id,
            &row.name,
            fee_schedule_id,
            allowed_fee_schedule_id,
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
    insert_plan_frequency_limits(ctx, &plan_id, row)?;
    insert_plan_category_coinsurance(ctx, &plan_id, row)?;
    ctx.finish_row(
        Some((ENTITY_INSURANCE_PLAN, &row.source_id)),
        "insurance_plan",
        &plan_id,
        None,
    )
}

fn insert_plan_category_coinsurance(
    ctx: &mut BatchCtx<'_>,
    plan_id: &str,
    row: &InsurancePlanRow,
) -> rusqlite::Result<()> {
    let mut seen_categories = BTreeSet::new();
    for rule in &row.category_coinsurance {
        if !seen_categories.insert(rule.category.as_str()) {
            ctx.warn_as(
                "insurance_plan_category_coinsurance",
                &row.source_id,
                format!(
                    "duplicate category coinsurance '{}' skipped",
                    rule.category
                ),
            );
            continue;
        }
        ctx.db.conn().execute(
            "INSERT INTO insurance_plan_category_coinsurance \
             (insurance_plan_id, category, coinsurance_percent, deductible_applies) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                plan_id,
                &rule.category,
                rule.coinsurance_percent,
                i64::from(rule.deductible_applies),
            ],
        )?;
        ctx.summary.add(keys::INSURANCE_PLAN_CATEGORY_COINSURANCE, 1);
    }
    Ok(())
}

fn insert_plan_frequency_limits(
    ctx: &mut BatchCtx<'_>,
    plan_id: &str,
    row: &InsurancePlanRow,
) -> rusqlite::Result<()> {
    let mut seen_categories = BTreeSet::new();
    for limit in &row.frequency_limits {
        if !seen_categories.insert(limit.category.as_str()) {
            ctx.warn_as(
                "insurance_plan_frequency_limit",
                &row.source_id,
                format!(
                    "duplicate frequency limit category '{}' skipped",
                    limit.category
                ),
            );
            continue;
        }
        ctx.db.conn().execute(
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
        ctx.summary.add(keys::INSURANCE_PLAN_FREQUENCY_LIMITS, 1);
    }
    Ok(())
}

pub fn import_bundle_patient_coverages(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    coverages: &[PatientCoverageRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PATIENT_COVERAGES,
        category: "coverage",
        source_table: PATIENT_COVERAGES_FILE,
        skipped_key: keys::PATIENT_COVERAGES_SKIPPED,
        imported_key: keys::PATIENT_COVERAGES,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_PATIENT_COVERAGES,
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
            for row in coverages {
                import_one_patient_coverage(&mut ctx, row)?;
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

fn import_one_patient_coverage(
    ctx: &mut BatchCtx<'_>,
    row: &PatientCoverageRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_COVERAGE, &row.source_id, "coverage")? {
        return Ok(());
    }
    let Some(patient) =
        lookup_patient_refs(ctx.db, &ctx.org.source_system, &row.patient_source_id)?
    else {
        ctx.skip(
            &row.source_id,
            format!("patient {} not imported", row.patient_source_id),
        );
        return Ok(());
    };
    let Some((_, subscriber_person_id)) = lookup_patient_and_person(
        ctx.db,
        &ctx.org.source_system,
        &row.subscriber_patient_source_id,
    )?
    else {
        ctx.skip(
            &row.source_id,
            format!(
                "subscriber patient {} not imported",
                row.subscriber_patient_source_id
            ),
        );
        return Ok(());
    };
    if row.subscriber_relationship == "self" && subscriber_person_id != patient.person_id {
        ctx.skip(
            &row.source_id,
            "self subscriber relationship requires subscriber to match patient",
        );
        return Ok(());
    }
    let Some(plan_id) = ctx.require_ref(
        &row.source_id,
        ENTITY_INSURANCE_PLAN,
        &row.insurance_plan_source_id,
        "insurance_plan",
    )?
    else {
        return Ok(());
    };
    if coverage_interval_overlaps(
        ctx.db,
        &patient.chart_id,
        &row.ordinal,
        &row.effective_from,
        row.effective_to.as_deref(),
    )? {
        ctx.skip(
            &row.source_id,
            format!(
                "overlapping {} coverage interval for patient {}",
                row.ordinal, row.patient_source_id
            ),
        );
        return Ok(());
    }
    let coverage_id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, group_number, ordinal, effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            coverage_id,
            patient.chart_id,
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
        import_coverage_accumulators(ctx, &coverage_id, &plan_id, row)?;
    }
    ctx.finish_row(
        Some((ENTITY_COVERAGE, &row.source_id)),
        "coverage",
        &coverage_id,
        Some(&patient.patient_id),
    )
}

fn import_coverage_accumulators(
    ctx: &mut BatchCtx<'_>,
    coverage_id: &str,
    plan_id: &str,
    row: &PatientCoverageRow,
) -> rusqlite::Result<()> {
    let plan_caps = load_plan_caps(ctx.db, plan_id)?;
    for adjustment in &row.accumulator_adjustments {
        let Ok(year_start) = parse_iso_date(
            PATIENT_COVERAGES_FILE,
            None,
            "benefit_year_start",
            &adjustment.benefit_year_start,
        ) else {
            continue;
        };
        if let Some(reason) = validate_accumulator_against_plan(adjustment, year_start, &plan_caps)
        {
            ctx.warn_as("benefit_accumulator_adjustment", &row.source_id, reason);
            continue;
        }
        let adjustment_id = new_ulid(ctx.db)?;
        ctx.db.conn().execute(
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
                SqlInstant(ctx.db.now_utc()),
                ctx.request.user_id,
                ctx.command.id(),
            ],
        )?;
        ctx.summary.add(keys::BENEFIT_ACCUMULATOR_ADJUSTMENTS, 1);
    }
    Ok(())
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
