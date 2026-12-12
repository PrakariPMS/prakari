use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::access;
use crate::bundle_import::batch::{
    BatchCtx, BatchSpec, external_id_exists, lookup_external_id, lookup_patient_and_person,
};
use crate::bundle_import::types::*;
use crate::bundle_import::validate;
use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::{SqlDate, no_date};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::imports::{self, ImportError};
use crate::local_time;
use crate::organization;
use crate::patients::{self, NewPatient};
use crate::permissions::{Access, OWNER_TEMPLATE, Permission};

const INSTALL_BUNDLE: &str = "install_bundle";
const INSTALL_KEY: &str = "bundle-install";
const CONVERSION_USER_NAME: &str = "Conversion";

const IMPORT_PROCEDURE_CODES: &str = "import_bundle_procedure_codes";
const IMPORT_FEE_SCHEDULES: &str = "import_bundle_fee_schedules";
const IMPORT_FEE_SCHEDULE_DEFAULTS: &str = "import_bundle_fee_schedule_defaults";
const IMPORT_FEES: &str = "import_bundle_fees";
const IMPORT_PROVIDERS: &str = "import_bundle_providers";
const IMPORT_OPERATORIES: &str = "import_bundle_operatories";
const IMPORT_PATIENTS: &str = "import_bundle_patients";
const IMPORT_RESPONSIBLE_PARTIES: &str = "import_bundle_responsible_parties";
const IMPORT_TERMINATIONS: &str = "import_bundle_terminations";

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub(crate) const ENTITY_BUILDING: &str = "building";
pub(crate) const ENTITY_OFFICE: &str = "office";
pub(crate) const ENTITY_FEE_SCHEDULE: &str = "fee_schedule";
pub(crate) const ENTITY_PROVIDER: &str = "provider";
pub(crate) const ENTITY_OPERATORY: &str = "operatory";
pub(crate) const ENTITY_PATIENT: &str = "patient";
pub(crate) const ENTITY_CHART_NUMBER: &str = "chart_number";

#[derive(Debug, Clone)]
pub struct BundleOrganization {
    pub practice_id: String,
    pub source_system: String,
    pub offices: BTreeMap<String, String>,
}

impl BundleOrganization {
    pub(crate) fn load(db: &Db, source_system: &str) -> rusqlite::Result<Self> {
        let practice_id: String =
            db.conn()
                .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))?;
        let mut statement = db.conn().prepare(
            "SELECT raw_value, target_id FROM external_identifier \
             WHERE source = ?1 AND entity_type = ?2",
        )?;
        let rows = statement.query_map(params![source_system, ENTITY_OFFICE], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut offices = BTreeMap::new();
        for row in rows {
            let (source_id, office_id) = row?;
            offices.insert(source_id, office_id);
        }
        Ok(BundleOrganization {
            practice_id,
            source_system: source_system.to_string(),
            offices,
        })
    }

    pub(crate) fn office_id(&self, source_id: &str) -> Option<&str> {
        self.offices.get(source_id).map(String::as_str)
    }
}

pub fn install_bundle(
    db: &Db,
    source_system: &str,
    practice: &PracticeFile,
) -> Result<String, CommandError> {
    let hash = crate::sha256::sha256_hex(
        format!("{INSTALL_BUNDLE}:{source_system}:{}", practice.name).as_bytes(),
    );
    commands::run_as_system(
        db,
        INSTALL_BUNDLE,
        INSTALL_KEY,
        &hash,
        |db, request, command| {
            if access::human_user_exists(db)? {
                return Err(CommandError::Import(ImportError::HumanUserExists));
            }
            let practice_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO practice (id, name, timezone) VALUES (?1, ?2, ?3)",
                params![practice_id, practice.name, practice.timezone],
            )?;
            organization::insert_chart_of_accounts(db, &practice_id)?;

            let mut building_map = BTreeMap::new();
            for building in &practice.buildings {
                let building_id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO building (id, street, city, region, postal_code, timezone) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        building_id,
                        building.street,
                        building.city,
                        building.region,
                        building.postal_code,
                        building.timezone,
                    ],
                )?;
                imports::record_external_identifier(
                    db,
                    source_system,
                    ENTITY_BUILDING,
                    &building.source_id,
                    &building_id,
                )?;
                building_map.insert(building.source_id.as_str(), building_id);
            }

            for office in &practice.offices {
                let building_id = building_map
                    .get(office.building_source_id.as_str())
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                let office_id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO office (id, practice_id, building_id, name) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![office_id, practice_id, building_id, office.name],
                )?;
                imports::record_external_identifier(
                    db,
                    source_system,
                    ENTITY_OFFICE,
                    &office.source_id,
                    &office_id,
                )?;
            }

            let actor_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO user (id, name) VALUES (?1, ?2)",
                params![actor_id, CONVERSION_USER_NAME],
            )?;
            let role = access::role_for_template(db, OWNER_TEMPLATE)?
                .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows)?;
            access::insert_assignment(db, &actor_id, &role, None)?;
            commands::audit_success(
                db,
                request,
                INSTALL_BUNDLE,
                "practice",
                &practice_id,
                None,
                command,
            )?;
            Ok(actor_id)
        },
    )
}

pub fn import_bundle_procedure_codes(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    codes: &[ProcedureCodeRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PROCEDURE_CODES,
        category: "procedure_code",
        source_table: PROCEDURE_CODES_FILE,
        skipped_key: keys::PROCEDURE_CODES_SKIPPED,
        imported_key: keys::PROCEDURE_CODES,
    };
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_PROCEDURE_CODES,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let import_year = local_time::practice_today(db, &organization.practice_id)
                .map_err(CommandError::Zone)?
                .year()
                .clamp(1, 9999);
            let effective_from = format!("{import_year:04}-01-01");
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for row in codes {
                let existing: Option<String> = ctx
                    .db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
                        params![organization.practice_id, row.code],
                        |r| r.get(0),
                    )
                    .optional()?;
                if existing.is_some() {
                    ctx.skip(&row.code, "duplicate procedure code skipped");
                    continue;
                }
                let id = new_ulid(ctx.db)?;
                ctx.db.conn().execute(
                    "INSERT INTO procedurecode (id, practice_id, code, chart_effect, coverage_category) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        id,
                        organization.practice_id,
                        row.code,
                        row.chart_effect,
                        row.coverage_category,
                    ],
                )?;
                ctx.db.conn().execute(
                    "INSERT INTO procedurecode_revision \
                     (procedure_code_id, edition, effective_from, description, is_retired) \
                     VALUES (?1, ?2, ?3, ?4, 0)",
                    params![id, import_year, effective_from, row.description],
                )?;
                ctx.finish_row(None, "procedurecode", &id, None)?;
            }
            Ok(format!("{} procedure codes", codes.len()))
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_fee_schedules(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    schedules: &[FeeScheduleRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_FEE_SCHEDULES,
        category: "fee_schedule",
        source_table: FEE_SCHEDULES_FILE,
        skipped_key: keys::FEE_SCHEDULES_SKIPPED,
        imported_key: keys::FEE_SCHEDULES,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_FEE_SCHEDULES, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in schedules {
            if ctx.skip_if_duplicate(ENTITY_FEE_SCHEDULE, &row.source_id, "fee_schedule")? {
                continue;
            }
            let fee_schedule_id = new_ulid(ctx.db)?;
            ctx.db.conn().execute(
                "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    fee_schedule_id,
                    organization.practice_id,
                    row.name,
                    i64::from(row.hidden),
                ],
            )?;
            ctx.finish_row(
                Some((ENTITY_FEE_SCHEDULE, &row.source_id)),
                "fee_schedule",
                &fee_schedule_id,
                None,
            )?;
            if row.hidden {
                ctx.summary.add(keys::FEE_SCHEDULES_HIDDEN, 1);
            }
        }
        Ok(format!("{} fee schedules", schedules.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_fee_schedule_defaults(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    practice: &PracticeFile,
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_FEE_SCHEDULE_DEFAULTS,
        category: "fee_schedule",
        source_table: PRACTICE_FILE,
        skipped_key: keys::FEE_SCHEDULES_SKIPPED,
        imported_key: keys::FEE_SCHEDULES,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_FEE_SCHEDULE_DEFAULTS,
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
            if let Some(sched_source_id) = practice.default_fee_schedule_source_id.as_deref() {
                match ctx.optional_ref(ENTITY_FEE_SCHEDULE, Some(sched_source_id))? {
                    Some(schedule_id) => {
                        ctx.db.conn().execute(
                            "UPDATE practice SET default_fee_schedule_id = ?2 WHERE id = ?1",
                            params![&organization.practice_id, schedule_id],
                        )?;
                        ctx.audit("practice", &organization.practice_id, None)?;
                    }
                    None => ctx.warn(
                        "practice",
                        format!("unmapped default_fee_schedule_source_id {sched_source_id}"),
                    ),
                }
            }
            for office in &practice.offices {
                let Some(sched_source_id) = office.default_fee_schedule_source_id.as_deref()
                else {
                    continue;
                };
                let Some(office_id) = organization.office_id(&office.source_id) else {
                    ctx.warn(
                        &office.source_id,
                        format!("unmapped office_source_id {}", office.source_id),
                    );
                    continue;
                };
                match ctx.optional_ref(ENTITY_FEE_SCHEDULE, Some(sched_source_id))? {
                    Some(schedule_id) => {
                        ctx.db.conn().execute(
                            "UPDATE office SET default_fee_schedule_id = ?2 WHERE id = ?1",
                            params![office_id, schedule_id],
                        )?;
                        ctx.audit("office", office_id, None)?;
                    }
                    None => ctx.warn(
                        &office.source_id,
                        format!("unmapped default_fee_schedule_source_id {sched_source_id}"),
                    ),
                }
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_fees(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    fees: &[FeeRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_FEES,
        category: "fee",
        source_table: FEES_FILE,
        skipped_key: keys::FEES_SKIPPED,
        imported_key: keys::FEES,
    };
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_FEES,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for row in fees {
                let row_id = format!("{}:{}", row.fee_schedule_source_id, row.code);
                let Some(fee_schedule_id) = ctx.require_ref(
                    &row_id,
                    ENTITY_FEE_SCHEDULE,
                    &row.fee_schedule_source_id,
                    "fee_schedule",
                )?
                else {
                    continue;
                };
                let code_id: Option<String> = ctx
                    .db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
                        params![organization.practice_id, row.code],
                        |result| result.get(0),
                    )
                    .optional()?;
                let Some(procedure_code_id) = code_id else {
                    ctx.skip(&row_id, format!("procedure code {} not imported", row.code));
                    continue;
                };
                let office_id = match row.office_source_id.as_deref() {
                    Some(office_source_id) => match organization.office_id(office_source_id) {
                        Some(id) => Some(id),
                        None => {
                            ctx.skip(&row_id, format!("unmapped office_source_id {office_source_id}"));
                            continue;
                        }
                    },
                    None => None,
                };
                let provider_id = match row.provider_source_id.as_deref() {
                    Some(provider_source_id) => match ctx.require_ref(
                        &row_id,
                        ENTITY_PROVIDER,
                        provider_source_id,
                        "provider",
                    )? {
                        Some(id) => Some(id),
                        None => continue,
                    },
                    None => None,
                };
                let Ok(effective_from) =
                    validate::parse_iso_date(FEES_FILE, None, "effective_from", &row.effective_from)
                else {
                    ctx.skip(&row_id, format!("invalid effective_from {}", row.effective_from));
                    continue;
                };
                let effective_sql = SqlDate(effective_from);
                ctx.db.conn().execute(
                    "INSERT INTO fee \
                     (fee_schedule_id, procedure_code_id, office_id, provider_id, effective_from, amount_cents) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT (fee_schedule_id, procedure_code_id, COALESCE(office_id, ''), COALESCE(provider_id, ''), effective_from) \
                     DO UPDATE SET amount_cents = excluded.amount_cents",
                    params![
                        fee_schedule_id,
                        procedure_code_id,
                        office_id,
                        provider_id,
                        effective_sql,
                        row.amount_cents,
                    ],
                )?;
                let fee_id: i64 = ctx.db.conn().query_row(
                    "SELECT id FROM fee \
                     WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2 \
                       AND office_id IS ?3 AND provider_id IS ?4 AND effective_from = ?5",
                    params![
                        fee_schedule_id,
                        procedure_code_id,
                        office_id,
                        provider_id,
                        effective_sql,
                    ],
                    |result| result.get(0),
                )?;
                ctx.finish_row(None, "fee", &fee_id.to_string(), None)?;
            }
            Ok(format!("{} fees", fees.len()))
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_providers(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    providers: &[ProviderRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PROVIDERS,
        category: "provider",
        source_table: PROVIDERS_FILE,
        skipped_key: keys::PROVIDERS_SKIPPED,
        imported_key: keys::PROVIDERS,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PROVIDERS, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in providers {
            if ctx.skip_if_duplicate(ENTITY_PROVIDER, &row.source_id, "provider")? {
                continue;
            }
            let provider_id = new_ulid(ctx.db)?;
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
            ctx.db.conn().execute(
                "INSERT INTO provider (id, practice_id, name, terminated_on, provider_role, fee_schedule_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    provider_id,
                    organization.practice_id,
                    row.name,
                    row.terminated_on,
                    row.role,
                    fee_schedule_id,
                ],
            )?;
            ctx.record_external_id(ENTITY_PROVIDER, &row.source_id, &provider_id)?;
            insert_provider_offices(&mut ctx, &provider_id, row)?;
            ctx.finish_row(None, "provider", &provider_id, None)?;
            if row.hidden {
                ctx.summary.add(keys::PROVIDERS_HIDDEN, 1);
            }
        }
        Ok(format!("{} providers", providers.len()))
    })?;
    Ok(summary)
}

fn insert_provider_offices(
    ctx: &mut BatchCtx<'_>,
    provider_id: &str,
    row: &ProviderRow,
) -> rusqlite::Result<()> {
    for membership in &row.offices {
        let Some(office_id) = ctx.org.office_id(&membership.office_source_id) else {
            ctx.warn_as(
                "provider_office",
                &row.source_id,
                format!("unmapped office_source_id {}", membership.office_source_id),
            );
            continue;
        };
        ctx.db.conn().execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from, effective_to) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                provider_id,
                office_id,
                membership.effective_from,
                membership.effective_to,
            ],
        )?;
    }
    Ok(())
}

pub fn import_bundle_operatories(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    operatories: &[OperatoryRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_OPERATORIES,
        category: "operatory",
        source_table: OPERATORIES_FILE,
        skipped_key: keys::OPERATORIES_SKIPPED,
        imported_key: keys::OPERATORIES,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_OPERATORIES, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in operatories {
            if ctx.skip_if_duplicate(ENTITY_OPERATORY, &row.source_id, "operatory")? {
                continue;
            }
            let Some(office_id) =
                ctx.require_office(&row.source_id, "office_source_id", &row.office_source_id)
            else {
                continue;
            };
            let operatory_id = new_ulid(ctx.db)?;
            ctx.db.conn().execute(
                "INSERT INTO operatory (id, office_id, name, terminated_on, kind) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    operatory_id,
                    office_id,
                    row.name,
                    row.terminated_on,
                    row.kind
                ],
            )?;
            ctx.finish_row(
                Some((ENTITY_OPERATORY, &row.source_id)),
                "operatory",
                &operatory_id,
                None,
            )?;
            if row.hidden {
                ctx.summary.add(keys::OPERATORIES_HIDDEN, 1);
            }
        }
        Ok(format!("{} operatories", operatories.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_patients(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    patients: &[PatientRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PATIENTS,
        category: "patient",
        source_table: PATIENTS_FILE,
        skipped_key: keys::PATIENTS_SKIPPED,
        imported_key: keys::PATIENTS,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PATIENTS, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in patients {
            import_one_patient(&mut ctx, row)?;
        }
        Ok(format!("{} patients", patients.len()))
    })?;
    Ok(summary)
}

fn import_one_patient(ctx: &mut BatchCtx<'_>, row: &PatientRow) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_PATIENT, &row.source_id, "patient")? {
        return Ok(());
    }
    let Some(home_office_id) = ctx.require_office(
        &row.source_id,
        "home_office_source_id",
        &row.home_office_source_id,
    ) else {
        return Ok(());
    };
    let provider_of_record_id =
        ctx.optional_ref(ENTITY_PROVIDER, row.provider_of_record_source_id.as_deref())?;
    let preferred_name =
        patients::normalised_preferred_name(row.preferred_name.as_deref(), &row.first_name);
    let sex = validate::normalize_sex(row.sex.as_deref());
    let person_id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO person (id, first_name, last_name, birth_date, preferred_name, sex, language) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            person_id,
            row.first_name,
            row.last_name,
            row.birth_date,
            preferred_name,
            sex,
            row.language,
        ],
    )?;
    let patient_id = new_ulid(ctx.db)?;
    patients::insert_patient(
        ctx.db,
        &patient_id,
        &NewPatient {
            person_id: &person_id,
            practice_id: &ctx.org.practice_id,
            home_office_id,
        },
    )?;
    if let Some(provider_id) = provider_of_record_id.as_deref() {
        ctx.db.conn().execute(
            "UPDATE patient SET provider_of_record_id = ?2 WHERE id = ?1",
            params![patient_id, provider_id],
        )?;
    }
    patients::insert_office_chart(ctx.db, &patient_id)?;
    let fee_schedule_override_id = ctx.optional_ref(
        ENTITY_FEE_SCHEDULE,
        row.fee_schedule_override_source_id.as_deref(),
    )?;
    if let Some(source_sched) = row.fee_schedule_override_source_id.as_deref()
        && fee_schedule_override_id.is_none()
    {
        ctx.warn(
            &row.source_id,
            format!("unmapped fee_schedule_override_source_id {source_sched}"),
        );
    }
    if let Some(sched_id) = fee_schedule_override_id.as_deref() {
        ctx.db.conn().execute(
            "UPDATE chart SET fee_schedule_override_id = ?2 WHERE patient_id = ?1 AND role = 'office'",
            params![patient_id, sched_id],
        )?;
    }
    ctx.record_external_id(ENTITY_PATIENT, &row.source_id, &patient_id)?;
    record_patient_extra_external_ids(ctx, &patient_id, row)?;
    ctx.finish_row(None, "patient", &patient_id, Some(&patient_id))
}

fn record_patient_extra_external_ids(
    ctx: &mut BatchCtx<'_>,
    patient_id: &str,
    row: &PatientRow,
) -> rusqlite::Result<()> {
    if let Some(chart_number) = &row.chart_number {
        if external_id_exists(
            ctx.db,
            &ctx.org.source_system,
            ENTITY_CHART_NUMBER,
            chart_number,
        )? {
            ctx.summary.add(keys::CHART_NUMBERS_DUPLICATE, 1);
            ctx.warn(
                &row.source_id,
                format!("duplicate chart_number '{chart_number}' skipped"),
            );
        } else {
            ctx.record_external_id(ENTITY_CHART_NUMBER, chart_number, patient_id)?;
        }
    }
    for extra in &row.additional_external_ids {
        if external_id_exists(
            ctx.db,
            &ctx.org.source_system,
            &extra.entity_type,
            &extra.raw_value,
        )? {
            ctx.warn(
                &row.source_id,
                format!(
                    "duplicate additional external id {}:{} skipped",
                    extra.entity_type, extra.raw_value
                ),
            );
        } else {
            ctx.record_external_id(&extra.entity_type, &extra.raw_value, patient_id)?;
        }
    }
    Ok(())
}

pub fn import_bundle_responsible_parties(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    rows: &[ResponsiblePartyRow],
    default_patient_source_ids: &[String],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_RESPONSIBLE_PARTIES,
        category: "responsible_party",
        source_table: RESPONSIBLE_PARTIES_FILE,
        skipped_key: keys::RESPONSIBLE_PARTIES_SKIPPED,
        imported_key: keys::RESPONSIBLE_PARTIES,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_RESPONSIBLE_PARTIES,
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
            let sentinel = no_date().format("%Y-%m-%d").to_string();
            let mut explicit_patients = BTreeSet::new();
            for row in rows {
                if import_explicit_responsible_party(&mut ctx, row, &sentinel)? {
                    explicit_patients.insert(row.patient_source_id.as_str());
                }
            }
            for patient_source_id in default_patient_source_ids {
                import_default_responsible_party(
                    &mut ctx,
                    &explicit_patients,
                    patient_source_id,
                    &sentinel,
                )?;
            }
            Ok(format!(
                "{} responsible parties",
                ctx.summary.count(keys::RESPONSIBLE_PARTIES)
            ))
        },
    )?;
    Ok(summary)
}

fn import_default_responsible_party(
    ctx: &mut BatchCtx<'_>,
    explicit_patients: &BTreeSet<&str>,
    patient_source_id: &str,
    sentinel: &str,
) -> rusqlite::Result<()> {
    if explicit_patients.contains(patient_source_id) {
        return Ok(());
    }
    let Some((patient_id, person_id)) =
        lookup_patient_and_person(ctx.db, &ctx.org.source_system, patient_source_id)?
    else {
        return Ok(());
    };
    if has_overlapping_responsible_party(ctx.db, &patient_id, sentinel)? {
        return Ok(());
    }
    insert_responsible_party(ctx, &patient_id, &person_id, sentinel)
}

fn import_explicit_responsible_party(
    ctx: &mut BatchCtx<'_>,
    row: &ResponsiblePartyRow,
    sentinel: &str,
) -> rusqlite::Result<bool> {
    let Some((patient_id, patient_person_id)) =
        lookup_patient_and_person(ctx.db, &ctx.org.source_system, &row.patient_source_id)?
    else {
        ctx.skip(&row.patient_source_id, "patient not imported");
        return Ok(false);
    };
    let guarantor_person_id = if row.guarantor_patient_source_id == row.patient_source_id {
        patient_person_id
    } else {
        match lookup_patient_and_person(
            ctx.db,
            &ctx.org.source_system,
            &row.guarantor_patient_source_id,
        )? {
            Some((_, person_id)) => person_id,
            None => {
                ctx.warn(
                    &row.patient_source_id,
                    format!(
                        "guarantor {} not imported; defaulted to self",
                        row.guarantor_patient_source_id
                    ),
                );
                patient_person_id
            }
        }
    };
    let effective_from = row.effective_from.as_deref().unwrap_or(sentinel);
    if has_overlapping_responsible_party(ctx.db, &patient_id, effective_from)? {
        ctx.skip(
            &row.patient_source_id,
            "overlapping responsible_party interval skipped",
        );
        return Ok(false);
    }
    insert_responsible_party(ctx, &patient_id, &guarantor_person_id, effective_from)?;
    Ok(true)
}

fn insert_responsible_party(
    ctx: &mut BatchCtx<'_>,
    patient_id: &str,
    person_id: &str,
    effective_from: &str,
) -> rusqlite::Result<()> {
    let id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4)",
        params![id, patient_id, person_id, effective_from],
    )?;
    ctx.finish_row(None, "responsible_party", &id, Some(patient_id))
}

#[derive(Clone, Copy)]
enum TerminationTarget {
    Provider,
    Operatory,
}

pub fn import_bundle_terminations(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    providers: &[ProviderRow],
    operatories: &[OperatoryRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_TERMINATIONS,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let fallback_today = local_time::practice_today(db, &organization.practice_id)
                .map_err(CommandError::Zone)?;
            for provider in providers {
                if provider.hidden
                    && provider.terminated_on.is_none()
                    && terminate_hidden_resource(
                        db,
                        request,
                        command,
                        organization,
                        TerminationTarget::Provider,
                        &provider.source_id,
                        fallback_today,
                        &mut summary,
                        exceptions,
                    )?
                {
                    summary.add(keys::TERMINATIONS_PROVIDERS, 1);
                }
            }
            for operatory in operatories {
                if operatory.hidden
                    && operatory.terminated_on.is_none()
                    && terminate_hidden_resource(
                        db,
                        request,
                        command,
                        organization,
                        TerminationTarget::Operatory,
                        &operatory.source_id,
                        fallback_today,
                        &mut summary,
                        exceptions,
                    )?
                {
                    summary.add(keys::TERMINATIONS_OPERATORIES, 1);
                }
            }
            Ok("bundle terminations".to_string())
        },
    )?;
    Ok(summary)
}

#[allow(clippy::too_many_arguments)]
fn terminate_hidden_resource(
    db: &Db,
    request: &CommandRequest,
    command: &Command,
    organization: &BundleOrganization,
    target: TerminationTarget,
    source_id: &str,
    fallback_today: NaiveDate,
    summary: &mut Summary,
    exceptions: &mut Vec<ImportException>,
) -> Result<bool, CommandError> {
    let (entity_type, reservation_col, audit_table, source_table) = match target {
        TerminationTarget::Provider => (ENTITY_PROVIDER, "provider_id", "provider", PROVIDERS_FILE),
        TerminationTarget::Operatory => {
            (ENTITY_OPERATORY, "operatory_id", "operatory", OPERATORIES_FILE)
        }
    };
    let Some(resource_id) =
        lookup_external_id(db, &organization.source_system, entity_type, source_id)?
    else {
        return Ok(false);
    };
    let day = match last_reservation_day(
        db,
        reservation_col,
        &resource_id,
        &organization.source_system,
    )? {
        Some(historical) => historical,
        None => {
            summary.add(keys::DATE_FALLBACKS, 1);
            exceptions.push(ImportException::new(
                "date_fallback",
                source_table,
                source_id,
                "hidden resource had no termination date or reservation history; defaulted to import date",
            ));
            fallback_today
        }
    };
    match target {
        TerminationTarget::Provider => {
            db.conn().execute(
                "UPDATE provider SET terminated_on = ?2 WHERE id = ?1",
                params![resource_id, SqlDate(day)],
            )?;
        }
        TerminationTarget::Operatory => {
            db.conn().execute(
                "UPDATE operatory SET terminated_on = ?2 WHERE id = ?1",
                params![resource_id, SqlDate(day)],
            )?;
        }
    }
    commands::audit_success(
        db,
        request,
        IMPORT_TERMINATIONS,
        audit_table,
        &resource_id,
        None,
        command,
    )?;
    Ok(true)
}

fn has_overlapping_responsible_party(
    db: &Db,
    patient_id: &str,
    effective_from: &str,
) -> rusqlite::Result<bool> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM responsible_party \
             WHERE patient_id = ?1 \
               AND effective_from < '9999-12-31' \
               AND ?2 < COALESCE(effective_to, '9999-12-31') \
             LIMIT 1",
            params![patient_id, effective_from],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn last_reservation_day(
    db: &Db,
    column: &str,
    resource_id: &str,
    source_system: &str,
) -> Result<Option<NaiveDate>, CommandError> {
    let query = format!(
        "SELECT r.ends_at, b.timezone \
         FROM resource_reservation r \
         JOIN office o ON o.id = r.office_id \
         JOIN building b ON b.id = o.building_id \
         WHERE r.{column} = ?1 AND r.source = ?2 AND r.released_at IS NULL \
         ORDER BY r.ends_at DESC \
         LIMIT 1"
    );
    let row: Option<(String, String)> = db
        .conn()
        .query_row(&query, params![resource_id, source_system], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    let Some((ends_at_raw, tz_name)) = row else {
        return Ok(None);
    };
    let tz = local_time::parse_zone(&tz_name).map_err(CommandError::Zone)?;
    let ends_utc = chrono::DateTime::parse_from_rfc3339(&ends_at_raw)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .ok();
    Ok(ends_utc.map(|dt| dt.with_timezone(&tz).date_naive()))
}
