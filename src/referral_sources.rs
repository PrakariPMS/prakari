use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Change, CommandError, CommandRequest, ReadTarget, Reader};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::registration::{self, RegistrationError};

const LIST_REFERRAL_SOURCES: &str = "list_referral_sources";
const SET_REFERRAL_SOURCE: &str = "set_referral_source";
const SET_PATIENT_REFERRAL: &str = "set_patient_referral";
const REFERRAL_SOURCE_TABLE: &str = "referral_source";
const PATIENT_TABLE: &str = "patient";
const REFERRAL_SOURCE_FIELD: &str = "referral_source_id";
const VIEW: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralSource {
    pub id: String,
    pub name: String,
    pub retired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferralSourceInput<'a> {
    pub id: Option<&'a str>,
    pub name: &'a str,
    pub retired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientReferral {
    pub source_id: String,
    pub source: String,
    pub note: Option<String>,
}

pub(crate) struct ChosenReferral {
    source_id: String,
    note: Option<String>,
}

pub fn list_referral_sources(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<ReferralSource>, CommandError> {
    commands::authorize_read(db, reader, LIST_REFERRAL_SOURCES, VIEW, ReadTarget::Query)?;
    let mut statement = db
        .conn()
        .prepare("SELECT id, name, retired FROM referral_source ORDER BY position")?;
    let sources = statement
        .query_map([], |row| {
            Ok(ReferralSource {
                id: row.get(0)?,
                name: row.get(1)?,
                retired: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(sources)
}

pub fn set_referral_source(
    db: &Db,
    request: &CommandRequest,
    source: &ReferralSourceInput,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_REFERRAL_SOURCE,
        request,
        CATALOG,
        None,
        |db, command_id| write_source(db, request, source, command_id),
    )
}

fn write_source(
    db: &Db,
    request: &CommandRequest,
    source: &ReferralSourceInput,
    command_id: &str,
) -> Result<String, RegistrationError> {
    let name = source.name.trim();
    if name.is_empty() {
        return Err(RegistrationError::ReferralSourceNameRequired);
    }
    let practice_id = local_time::the_practice_id(db)?;
    if let Some(id) = source.id {
        require_source_of_practice(db, id, &practice_id)?;
    }
    if name_is_taken(db, &practice_id, name, source.id)? {
        return Err(RegistrationError::ReferralSourceNameTaken);
    }
    let id = match source.id {
        Some(id) => {
            db.conn().execute(
                "UPDATE referral_source SET name = ?2, retired = ?3 WHERE id = ?1",
                params![id, name, source.retired],
            )?;
            id.to_string()
        }
        None => insert_source(db, &practice_id, name, source.retired)?,
    };
    commands::audit_success(
        db,
        request,
        SET_REFERRAL_SOURCE,
        REFERRAL_SOURCE_TABLE,
        &id,
        None,
        command_id,
    )?;
    Ok(id)
}

pub(crate) fn upsert_provider_source(
    db: &Db,
    practice_id: &str,
    existing_source_id: Option<&str>,
    name: &str,
    retired: bool,
) -> rusqlite::Result<String> {
    if let Some(id) = existing_source_id {
        db.conn().execute(
            "UPDATE referral_source SET name = ?2, retired = ?3 WHERE id = ?1",
            params![id, name, retired],
        )?;
        return Ok(id.to_string());
    }
    let existing: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM referral_source WHERE practice_id = ?1 AND name = ?2 COLLATE NOCASE",
            params![practice_id, name],
            |row| row.get(0),
        )
        .optional()?;
    match existing {
        Some(id) => {
            db.conn().execute(
                "UPDATE referral_source SET name = ?2, retired = ?3 WHERE id = ?1",
                params![&id, name, retired],
            )?;
            Ok(id)
        }
        None => insert_source(db, practice_id, name, retired),
    }
}

fn insert_source(
    db: &Db,
    practice_id: &str,
    name: &str,
    retired: bool,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position, retired) \
         VALUES (?1, ?2, ?3, \
                 (SELECT COALESCE(MAX(position), 0) + 1 FROM referral_source WHERE practice_id = ?2), \
                 ?4)",
        params![&id, practice_id, name, retired],
    )?;
    Ok(id)
}

fn name_is_taken(
    db: &Db,
    practice_id: &str,
    name: &str,
    own_id: Option<&str>,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM referral_source \
         WHERE practice_id = ?1 AND name = ?2 COLLATE NOCASE AND id IS NOT ?3)",
        params![practice_id, name, own_id],
        |row| row.get(0),
    )
}

fn require_source_of_practice(
    db: &Db,
    id: &str,
    practice_id: &str,
) -> Result<(), RegistrationError> {
    stored_retired(db, id, practice_id)?
        .map(drop)
        .ok_or(RegistrationError::ReferralSourceUnknown)
}

fn stored_retired(db: &Db, id: &str, practice_id: &str) -> rusqlite::Result<Option<bool>> {
    db.conn()
        .query_row(
            "SELECT retired FROM referral_source WHERE id = ?1 AND practice_id = ?2",
            [id, practice_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn chosen_referral(
    db: &Db,
    practice_id: &str,
    source_id: Option<&str>,
    note: Option<&str>,
) -> Result<Option<ChosenReferral>, RegistrationError> {
    let note = note.map(str::trim).filter(|text| !text.is_empty());
    let Some(source_id) = source_id else {
        return match note {
            Some(_) => Err(RegistrationError::ReferralNoteNeedsSource),
            None => Ok(None),
        };
    };
    match stored_retired(db, source_id, practice_id)? {
        None => Err(RegistrationError::ReferralSourceUnknown),
        Some(true) => Err(RegistrationError::ReferralSourceRetired),
        Some(false) => Ok(Some(ChosenReferral {
            source_id: source_id.to_string(),
            note: note.map(str::to_string),
        })),
    }
}

pub(crate) fn store_referral(
    db: &Db,
    patient_id: &str,
    referral: Option<&ChosenReferral>,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE patient SET referral_source_id = ?2, referral_note = ?3 WHERE id = ?1",
        params![
            patient_id,
            referral.map(|chosen| chosen.source_id.as_str()),
            referral.and_then(|chosen| chosen.note.as_deref())
        ],
    )?;
    Ok(())
}

pub fn set_patient_referral(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    referral_source_id: Option<&str>,
    note: Option<&str>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_PATIENT_REFERRAL,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| -> Result<String, RegistrationError> {
            let (practice_id, _) = registration::active_patient(db, patient_id)?;
            let chosen = chosen_referral(db, &practice_id, referral_source_id, note)?;
            let prior = patient_referral(db, patient_id)?.map(|referral| referral.source_id);
            store_referral(db, patient_id, chosen.as_ref())?;
            commands::record_changes(
                db,
                command_id,
                &[Change::of(
                    REFERRAL_SOURCE_FIELD,
                    prior,
                    chosen.as_ref().map(|chosen| chosen.source_id.as_str()),
                )],
            )?;
            commands::audit_success(
                db,
                request,
                SET_PATIENT_REFERRAL,
                PATIENT_TABLE,
                patient_id,
                Some(patient_id),
                command_id,
            )?;
            Ok(patient_id.to_string())
        },
    )
}

pub(crate) fn patient_referral(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Option<PatientReferral>> {
    db.conn()
        .query_row(
            "SELECT referral_source.id, referral_source.name, patient.referral_note \
             FROM patient JOIN referral_source ON referral_source.id = patient.referral_source_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok(PatientReferral {
                    source_id: row.get(0)?,
                    source: row.get(1)?,
                    note: row.get(2)?,
                })
            },
        )
        .optional()
}
