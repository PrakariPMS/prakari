use chrono::{LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::core_entities::{BundleOrganization, ENTITY_PATIENT};
use crate::bundle_import::types::{ImportException, Summary, keys};
use crate::commands::{self, Command, CommandRequest};
use crate::db::Db;
use crate::imports;
use crate::local_time;

#[derive(Clone, Copy)]
pub(super) struct BatchSpec {
    pub(super) operation: &'static str,
    pub(super) category: &'static str,
    pub(super) source_table: &'static str,
    pub(super) skipped_key: &'static str,
    pub(super) imported_key: &'static str,
}

pub(super) struct BatchCtx<'a> {
    pub(super) db: &'a Db,
    pub(super) request: &'a CommandRequest<'a>,
    pub(super) command: &'a Command,
    pub(super) org: &'a BundleOrganization,
    pub(super) summary: &'a mut Summary,
    pub(super) exceptions: &'a mut Vec<ImportException>,
    spec: BatchSpec,
}

impl<'a> BatchCtx<'a> {
    pub(super) fn new(
        db: &'a Db,
        request: &'a CommandRequest<'a>,
        command: &'a Command,
        org: &'a BundleOrganization,
        summary: &'a mut Summary,
        exceptions: &'a mut Vec<ImportException>,
        spec: BatchSpec,
    ) -> Self {
        Self {
            db,
            request,
            command,
            org,
            summary,
            exceptions,
            spec,
        }
    }

    pub(super) fn warn(&mut self, source_id: &str, reason: impl Into<String>) {
        self.exceptions.push(ImportException::new(
            self.spec.category,
            self.spec.source_table,
            source_id,
            reason,
        ));
    }

    pub(super) fn warn_as(&mut self, category: &str, source_id: &str, reason: impl Into<String>) {
        self.exceptions.push(ImportException::new(
            category,
            self.spec.source_table,
            source_id,
            reason,
        ));
    }

    pub(super) fn record_date_fallback(&mut self, source_id: &str, field: &str) {
        self.summary.add(keys::DATE_FALLBACKS, 1);
        self.warn_as(
            "date_fallback",
            source_id,
            format!("missing historical date ({field}); defaulted to import date"),
        );
    }

    pub(super) fn skip(&mut self, source_id: &str, reason: impl Into<String>) {
        self.summary.add(self.spec.skipped_key, 1);
        self.warn(source_id, reason);
    }

    pub(super) fn skip_as(
        &mut self,
        skipped_key: &str,
        category: &str,
        source_id: &str,
        reason: impl Into<String>,
    ) {
        self.summary.add(skipped_key, 1);
        self.warn_as(category, source_id, reason);
    }

    pub(super) fn skip_if_duplicate(
        &mut self,
        entity_type: &str,
        source_id: &str,
        label: &str,
    ) -> rusqlite::Result<bool> {
        if external_id_exists(self.db, &self.org.source_system, entity_type, source_id)? {
            self.skip(source_id, format!("duplicate {label} source_id skipped"));
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn require_office(
        &mut self,
        row_source_id: &str,
        field: &str,
        office_source_id: &str,
    ) -> Option<&'a str> {
        if let Some(office_id) = self.org.office_id(office_source_id) {
            return Some(office_id);
        }
        self.skip(
            row_source_id,
            format!("unmapped {field} {office_source_id}"),
        );
        None
    }

    pub(super) fn require_patient_chart(
        &mut self,
        row_source_id: &str,
        patient_source_id: &str,
    ) -> rusqlite::Result<Option<(String, String)>> {
        if let Some(found) =
            lookup_patient_chart(self.db, &self.org.source_system, patient_source_id)?
        {
            return Ok(Some(found));
        }
        self.skip(
            row_source_id,
            format!("patient {patient_source_id} not imported"),
        );
        Ok(None)
    }

    pub(super) fn require_ref(
        &mut self,
        row_source_id: &str,
        entity_type: &str,
        target_source_id: &str,
        entity_label: &str,
    ) -> rusqlite::Result<Option<String>> {
        if let Some(id) = lookup_external_id(
            self.db,
            &self.org.source_system,
            entity_type,
            target_source_id,
        )? {
            return Ok(Some(id));
        }
        self.skip(
            row_source_id,
            format!("{entity_label} {target_source_id} not imported"),
        );
        Ok(None)
    }

    pub(super) fn require_unmapped(
        &mut self,
        row_source_id: &str,
        entity_type: &str,
        target_source_id: &str,
        field_name: &str,
    ) -> rusqlite::Result<Option<String>> {
        if let Some(id) = lookup_external_id(
            self.db,
            &self.org.source_system,
            entity_type,
            target_source_id,
        )? {
            return Ok(Some(id));
        }
        self.skip(
            row_source_id,
            format!("unmapped {field_name} {target_source_id}"),
        );
        Ok(None)
    }

    pub(super) fn optional_ref(
        &self,
        entity_type: &str,
        source_id: Option<&str>,
    ) -> rusqlite::Result<Option<String>> {
        match source_id {
            Some(id) => lookup_external_id(self.db, &self.org.source_system, entity_type, id),
            None => Ok(None),
        }
    }

    pub(super) fn record_external_id(
        &self,
        entity_type: &str,
        raw_value: &str,
        target_id: &str,
    ) -> rusqlite::Result<()> {
        imports::record_external_identifier(
            self.db,
            &self.org.source_system,
            entity_type,
            raw_value,
            target_id,
        )
    }

    pub(super) fn audit(
        &self,
        audit_table: &str,
        target_id: &str,
        patient_id: Option<&str>,
    ) -> rusqlite::Result<()> {
        commands::audit_success(
            self.db,
            self.request,
            self.spec.operation,
            audit_table,
            target_id,
            patient_id,
            self.command,
        )
    }

    pub(super) fn finish_row(
        &mut self,
        external_id: Option<(&str, &str)>,
        audit_table: &str,
        target_id: &str,
        patient_id: Option<&str>,
    ) -> rusqlite::Result<()> {
        if let Some((entity_type, source_id)) = external_id {
            self.record_external_id(entity_type, source_id, target_id)?;
        }
        self.audit(audit_table, target_id, patient_id)?;
        self.summary.add(self.spec.imported_key, 1);
        Ok(())
    }
}

pub(super) struct PatientRefs {
    pub(super) patient_id: String,
    pub(super) person_id: String,
    pub(super) chart_id: String,
}

pub(super) fn historical_noon_utc(
    db: &Db,
    practice_id: &str,
    iso_date: Option<&str>,
) -> Option<NaiveDateTime> {
    let raw = iso_date?.trim();
    if raw.is_empty() {
        return None;
    }
    let day = NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()?;
    let noon = day.and_hms_opt(12, 0, 0)?;
    let zone = local_time::practice_zone(db, practice_id).ok()?;
    match zone.from_local_datetime(&noon) {
        LocalResult::Single(dt) => Some(dt.naive_utc()),
        LocalResult::Ambiguous(earlier, _) => Some(earlier.naive_utc()),
        LocalResult::None => Some(noon),
    }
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

pub(crate) fn lookup_patient_chart(
    db: &Db,
    source: &str,
    patient_source_id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .prepare_cached(
            "SELECT chart.patient_id, chart.id \
             FROM external_identifier \
             JOIN chart ON chart.patient_id = external_identifier.target_id AND chart.role = 'office' \
             WHERE external_identifier.source = ?1 \
               AND external_identifier.entity_type = ?2 \
               AND external_identifier.raw_value = ?3",
        )?
        .query_row(
            params![source, ENTITY_PATIENT, patient_source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(super) fn lookup_patient_refs(
    db: &Db,
    source: &str,
    patient_source_id: &str,
) -> rusqlite::Result<Option<PatientRefs>> {
    db.conn()
        .prepare_cached(
            "SELECT patient.id, patient.person_id, chart.id \
             FROM external_identifier \
             JOIN patient ON patient.id = external_identifier.target_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE external_identifier.source = ?1 \
               AND external_identifier.entity_type = ?2 \
               AND external_identifier.raw_value = ?3",
        )?
        .query_row(params![source, ENTITY_PATIENT, patient_source_id], |row| {
            Ok(PatientRefs {
                patient_id: row.get(0)?,
                person_id: row.get(1)?,
                chart_id: row.get(2)?,
            })
        })
        .optional()
}

pub(crate) fn lookup_procedure_code(
    db: &Db,
    practice_id: &str,
    code: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    let row: Option<(String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT p.id, \
                    (SELECT r.description FROM procedurecode_revision r \
                     WHERE r.procedure_code_id = p.id \
                     ORDER BY r.edition DESC LIMIT 1) \
             FROM procedurecode p \
             WHERE p.practice_id = ?1 AND p.code = ?2",
            params![practice_id, code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(id, desc)| (id, desc.unwrap_or_else(|| code.to_string()))))
}
