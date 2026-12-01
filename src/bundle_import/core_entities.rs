use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::access;
use crate::bundle_import::types::*;
use crate::commands::{self, CommandError, CommandRequest};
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
            for row in codes {
                let existing: Option<String> = db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
                        params![organization.practice_id, row.code],
                        |r| r.get(0),
                    )
                    .optional()?;
                if existing.is_some() {
                    summary.add(keys::PROCEDURE_CODES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "procedure_code".to_string(),
                        source_table: PROCEDURE_CODES_FILE.to_string(),
                        source_id: row.code.clone(),
                        reason: "duplicate procedure code skipped".to_string(),
                    });
                    continue;
                }
                let id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, organization.practice_id, row.code, row.chart_effect],
                )?;
                db.conn().execute(
                    "INSERT INTO procedurecode_revision \
                     (procedure_code_id, edition, effective_from, description, is_retired) \
                     VALUES (?1, ?2, ?3, ?4, 0)",
                    params![id, import_year, effective_from, row.description],
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_PROCEDURE_CODES,
                    "procedurecode",
                    &id,
                    None,
                    command,
                )?;
                summary.add(keys::PROCEDURE_CODES, 1);
            }
            Ok(format!("{} procedure codes", codes.len()))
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
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PROVIDERS, request, IMPORT, |db, command| {
        for row in providers {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_PROVIDER,
                &row.source_id,
            )? {
                summary.add(keys::PROVIDERS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "provider".to_string(),
                    source_table: PROVIDERS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate provider source_id skipped".to_string(),
                });
                continue;
            }
            let provider_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO provider (id, practice_id, name, terminated_on, provider_role) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    provider_id,
                    organization.practice_id,
                    row.name,
                    row.terminated_on,
                    row.role,
                ],
            )?;
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_PROVIDER,
                &row.source_id,
                &provider_id,
            )?;
            for membership in &row.offices {
                let Some(office_id) = organization.office_id(&membership.office_source_id) else {
                    exceptions.push(ImportException {
                        category: "provider_office".to_string(),
                        source_table: PROVIDERS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "unmapped office_source_id {}",
                            membership.office_source_id
                        ),
                    });
                    continue;
                };
                db.conn().execute(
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
            commands::audit_success(
                db,
                request,
                IMPORT_PROVIDERS,
                "provider",
                &provider_id,
                None,
                command,
            )?;
            summary.add(keys::PROVIDERS, 1);
            if row.hidden {
                summary.add(keys::PROVIDERS_HIDDEN, 1);
            }
        }
        Ok(format!("{} providers", providers.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_operatories(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    operatories: &[OperatoryRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_OPERATORIES, request, IMPORT, |db, command| {
        for row in operatories {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_OPERATORY,
                &row.source_id,
            )? {
                summary.add(keys::OPERATORIES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "operatory".to_string(),
                    source_table: OPERATORIES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate operatory source_id skipped".to_string(),
                });
                continue;
            }
            let Some(office_id) = organization.office_id(&row.office_source_id) else {
                summary.add(keys::OPERATORIES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "operatory".to_string(),
                    source_table: OPERATORIES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("unmapped office_source_id {}", row.office_source_id),
                });
                continue;
            };
            let operatory_id = new_ulid(db)?;
            db.conn().execute(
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
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_OPERATORY,
                &row.source_id,
                &operatory_id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_OPERATORIES,
                "operatory",
                &operatory_id,
                None,
                command,
            )?;
            summary.add(keys::OPERATORIES, 1);
            if row.hidden {
                summary.add(keys::OPERATORIES_HIDDEN, 1);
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
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PATIENTS, request, IMPORT, |db, command| {
        for row in patients {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_PATIENT,
                &row.source_id,
            )? {
                summary.add(keys::PATIENTS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "patient".to_string(),
                    source_table: PATIENTS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate patient source_id skipped".to_string(),
                });
                continue;
            }
            let Some(home_office_id) = organization.office_id(&row.home_office_source_id) else {
                summary.add(keys::PATIENTS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "patient".to_string(),
                    source_table: PATIENTS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!(
                        "unmapped home_office_source_id {}",
                        row.home_office_source_id
                    ),
                });
                continue;
            };
            let provider_of_record_id = match &row.provider_of_record_source_id {
                Some(provider_source_id) => lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_PROVIDER,
                    provider_source_id,
                )?,
                None => None,
            };
            let preferred_name =
                patients::normalised_preferred_name(row.preferred_name.as_deref(), &row.first_name);
            let person_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO person (id, first_name, last_name, birth_date, preferred_name, sex, language) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    person_id,
                    row.first_name,
                    row.last_name,
                    row.birth_date,
                    preferred_name,
                    row.sex,
                    row.language,
                ],
            )?;
            let patient_id = new_ulid(db)?;
            patients::insert_patient(
                db,
                &patient_id,
                &NewPatient {
                    person_id: &person_id,
                    practice_id: &organization.practice_id,
                    home_office_id,
                },
            )?;
            if let Some(provider_id) = provider_of_record_id.as_deref() {
                db.conn().execute(
                    "UPDATE patient SET provider_of_record_id = ?2 WHERE id = ?1",
                    params![patient_id, provider_id],
                )?;
            }
            patients::insert_office_chart(db, &patient_id)?;
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_PATIENT,
                &row.source_id,
                &patient_id,
            )?;
            if let Some(chart_number) = &row.chart_number {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_CHART_NUMBER,
                    chart_number,
                )? {
                    summary.add(keys::CHART_NUMBERS_DUPLICATE, 1);
                    exceptions.push(ImportException {
                        category: "patient".to_string(),
                        source_table: PATIENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("duplicate chart_number '{chart_number}' skipped"),
                    });
                } else {
                    imports::record_external_identifier(
                        db,
                        &organization.source_system,
                        ENTITY_CHART_NUMBER,
                        chart_number,
                        &patient_id,
                    )?;
                }
            }
            for extra in &row.additional_external_ids {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    &extra.entity_type,
                    &extra.raw_value,
                )? {
                    exceptions.push(ImportException {
                        category: "patient".to_string(),
                        source_table: PATIENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "duplicate additional external id {}:{} skipped",
                            extra.entity_type, extra.raw_value
                        ),
                    });
                } else {
                    imports::record_external_identifier(
                        db,
                        &organization.source_system,
                        &extra.entity_type,
                        &extra.raw_value,
                        &patient_id,
                    )?;
                }
            }
            commands::audit_success(
                db,
                request,
                IMPORT_PATIENTS,
                "patient",
                &patient_id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::PATIENTS, 1);
        }
        Ok(format!("{} patients", patients.len()))
    })?;
    Ok(summary)
}

pub fn import_bundle_responsible_parties(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    rows: &[ResponsiblePartyRow],
    default_patient_source_ids: &[String],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_RESPONSIBLE_PARTIES,
        request,
        IMPORT,
        |db, command| {
            let mut explicit_patients = BTreeSet::new();
            for row in rows {
                let Some((patient_id, patient_person_id)) = lookup_patient_and_person(
                    db,
                    &organization.source_system,
                    &row.patient_source_id,
                )?
                else {
                    summary.add(keys::RESPONSIBLE_PARTIES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "responsible_party".to_string(),
                        source_table: RESPONSIBLE_PARTIES_FILE.to_string(),
                        source_id: row.patient_source_id.clone(),
                        reason: "patient not imported".to_string(),
                    });
                    continue;
                };
                let guarantor_person_id =
                    if row.guarantor_patient_source_id == row.patient_source_id {
                        patient_person_id
                    } else {
                        match lookup_patient_and_person(
                            db,
                            &organization.source_system,
                            &row.guarantor_patient_source_id,
                        )? {
                            Some((_, person_id)) => person_id,
                            None => {
                                exceptions.push(ImportException {
                                    category: "responsible_party".to_string(),
                                    source_table: RESPONSIBLE_PARTIES_FILE.to_string(),
                                    source_id: row.patient_source_id.clone(),
                                    reason: format!(
                                        "guarantor {} not imported; defaulted to self",
                                        row.guarantor_patient_source_id
                                    ),
                                });
                                patient_person_id
                            }
                        }
                    };
                let effective_from = row
                    .effective_from
                    .clone()
                    .unwrap_or_else(|| no_date().format("%Y-%m-%d").to_string());
                if has_overlapping_responsible_party(db, &patient_id, &effective_from)? {
                    summary.add(keys::RESPONSIBLE_PARTIES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "responsible_party".to_string(),
                        source_table: RESPONSIBLE_PARTIES_FILE.to_string(),
                        source_id: row.patient_source_id.clone(),
                        reason: "overlapping responsible_party interval skipped".to_string(),
                    });
                    continue;
                }
                let id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, patient_id, guarantor_person_id, effective_from],
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_RESPONSIBLE_PARTIES,
                    "responsible_party",
                    &id,
                    Some(&patient_id),
                    command,
                )?;
                explicit_patients.insert(row.patient_source_id.as_str());
                summary.add(keys::RESPONSIBLE_PARTIES, 1);
            }

            let sentinel = no_date().format("%Y-%m-%d").to_string();
            for patient_source_id in default_patient_source_ids {
                if explicit_patients.contains(patient_source_id.as_str()) {
                    continue;
                }
                let Some((patient_id, person_id)) =
                    lookup_patient_and_person(db, &organization.source_system, patient_source_id)?
                else {
                    continue;
                };
                if has_overlapping_responsible_party(db, &patient_id, &sentinel)? {
                    continue;
                }
                let id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, patient_id, person_id, sentinel],
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_RESPONSIBLE_PARTIES,
                    "responsible_party",
                    &id,
                    Some(&patient_id),
                    command,
                )?;
                summary.add(keys::RESPONSIBLE_PARTIES, 1);
            }
            Ok(format!(
                "{} responsible parties",
                summary.count(keys::RESPONSIBLE_PARTIES)
            ))
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_terminations(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    providers: &[ProviderRow],
    operatories: &[OperatoryRow],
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
                if !provider.hidden || provider.terminated_on.is_some() {
                    continue;
                }
                let Some(provider_id) = lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_PROVIDER,
                    &provider.source_id,
                )?
                else {
                    continue;
                };
                let day = last_reservation_day(
                    db,
                    "provider_id",
                    &provider_id,
                    &organization.source_system,
                )?
                .unwrap_or(fallback_today);
                db.conn().execute(
                    "UPDATE provider SET terminated_on = ?2 WHERE id = ?1",
                    params![provider_id, SqlDate(day)],
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_TERMINATIONS,
                    "provider",
                    &provider_id,
                    None,
                    command,
                )?;
                summary.add(keys::TERMINATIONS_PROVIDERS, 1);
            }
            for operatory in operatories {
                if !operatory.hidden || operatory.terminated_on.is_some() {
                    continue;
                }
                let Some(operatory_id) = lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_OPERATORY,
                    &operatory.source_id,
                )?
                else {
                    continue;
                };
                let day = last_reservation_day(
                    db,
                    "operatory_id",
                    &operatory_id,
                    &organization.source_system,
                )?
                .unwrap_or(fallback_today);
                db.conn().execute(
                    "UPDATE operatory SET terminated_on = ?2 WHERE id = ?1",
                    params![operatory_id, SqlDate(day)],
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_TERMINATIONS,
                    "operatory",
                    &operatory_id,
                    None,
                    command,
                )?;
                summary.add(keys::TERMINATIONS_OPERATORIES, 1);
            }
            Ok("bundle terminations".to_string())
        },
    )?;
    Ok(summary)
}

pub(crate) fn external_id_exists(
    db: &Db,
    source: &str,
    entity_type: &str,
    raw_value: &str,
) -> rusqlite::Result<bool> {
    Ok(lookup_external_id(db, source, entity_type, raw_value)?.is_some())
}

pub(crate) fn lookup_external_id(
    db: &Db,
    source: &str,
    entity_type: &str,
    raw_value: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .prepare_cached(
            "SELECT target_id FROM external_identifier \
             WHERE source = ?1 AND entity_type = ?2 AND raw_value = ?3",
        )?
        .query_row(params![source, entity_type, raw_value], |row| row.get(0))
        .optional()
}

pub(crate) fn lookup_patient_and_person(
    db: &Db,
    source: &str,
    patient_source_id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .prepare_cached(
            "SELECT patient.id, patient.person_id \
             FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             WHERE external_identifier.source = ?1 \
               AND external_identifier.entity_type = ?2 \
               AND external_identifier.raw_value = ?3",
        )?
        .query_row(params![source, ENTITY_PATIENT, patient_source_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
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
