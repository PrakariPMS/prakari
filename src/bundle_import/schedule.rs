use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::availability::AvailabilityColumn;
use crate::bundle_import::core_entities::{
    BundleOrganization, ENTITY_OPERATORY, ENTITY_PATIENT, ENTITY_PROVIDER, external_id_exists,
    lookup_external_id,
};
use crate::bundle_import::types::*;
use crate::bundle_import::validate::{
    parse_iso_date, parse_iso_local_datetime, parse_iso_time, parse_utc_timestamp,
};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlInstant, local_datetime_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::imports;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::schedule::{self, ReservationRole};
use crate::visit_state::{self, VisitAction, VisitCtx, VisitState, flow_column};

const IMPORT_APPOINTMENT_TYPES: &str = "import_bundle_appointment_types";
const IMPORT_AVAILABILITY: &str = "import_bundle_availability";
const IMPORT_APPOINTMENTS: &str = "import_bundle_appointments";

const ENTITY_APPOINTMENT_TYPE: &str = "appointment_type";
const ENTITY_APPOINTMENT: &str = "appointment";

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

struct OfficeZones(BTreeMap<String, Tz>);

impl OfficeZones {
    fn new() -> Self {
        OfficeZones(BTreeMap::new())
    }

    fn of(&mut self, db: &Db, office_id: &str) -> Result<Tz, CommandError> {
        if let Some(zone) = self.0.get(office_id) {
            return Ok(*zone);
        }
        let tz_name: String = db.conn().query_row(
            "SELECT b.timezone FROM office o JOIN building b ON b.id = o.building_id WHERE o.id = ?1",
            [office_id],
            |row| row.get(0),
        )?;
        let zone = local_time::parse_zone(&tz_name).map_err(CommandError::Zone)?;
        self.0.insert(office_id.to_string(), zone);
        Ok(zone)
    }
}

pub fn import_bundle_appointment_types(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    types: &[AppointmentTypeRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_APPOINTMENT_TYPES,
        request,
        IMPORT,
        |db, command| {
            for row in types {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_APPOINTMENT_TYPE,
                    &row.source_id,
                )? {
                    summary.add(keys::APPOINTMENT_TYPES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment_type".to_string(),
                        source_table: APPOINTMENT_TYPES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate appointment_type source_id skipped".to_string(),
                    });
                    continue;
                }
                let duplicate_name: Option<String> = db
                    .conn()
                    .query_row(
                        "SELECT id FROM appointment_type WHERE practice_id = ?1 AND name = ?2",
                        params![organization.practice_id, row.name],
                        |r| r.get(0),
                    )
                    .optional()?;
                if duplicate_name.is_some() {
                    summary.add(keys::APPOINTMENT_TYPES_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment_type".to_string(),
                        source_table: APPOINTMENT_TYPES_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("duplicate appointment_type name '{}' skipped", row.name),
                    });
                    continue;
                }
                let default_minutes = match row.default_minutes {
                    Some(minutes) if minutes > 0 && minutes % 5 == 0 => Some(minutes),
                    Some(minutes) => {
                        exceptions.push(ImportException {
                            category: "appointment_type".to_string(),
                            source_table: APPOINTMENT_TYPES_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "invalid default_minutes {minutes} (must be positive multiple of 5); imported as null"
                            ),
                        });
                        None
                    }
                    None => None,
                };
                let exam_minutes = match row.exam_minutes {
                    Some(minutes)
                        if minutes > 0
                            && minutes % 5 == 0
                            && row.provider_role.as_deref() == Some("hygienist") =>
                    {
                        Some(minutes)
                    }
                    Some(minutes) => {
                        exceptions.push(ImportException {
                            category: "appointment_type".to_string(),
                            source_table: APPOINTMENT_TYPES_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "invalid exam_minutes {minutes} (must be positive multiple of 5 for hygienist role); dropped"
                            ),
                        });
                        None
                    }
                    None => None,
                };
                let procedure_code_id = match &row.procedure_code {
                    Some(code) => {
                        let found: Option<String> = db
                            .conn()
                            .query_row(
                                "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
                                params![organization.practice_id, code],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if found.is_none() {
                            exceptions.push(ImportException {
                                category: "appointment_type".to_string(),
                                source_table: APPOINTMENT_TYPES_FILE.to_string(),
                                source_id: row.source_id.clone(),
                                reason: format!(
                                    "unknown procedure_code '{code}'; imported as null"
                                ),
                            });
                        }
                        found
                    }
                    None => None,
                };
                let id = new_ulid(db)?;
                db.conn().execute(
                    "INSERT INTO appointment_type \
                     (id, practice_id, name, color, is_hidden, is_emergency, provider_role, \
                      default_minutes, exam_minutes, procedure_code_id) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        id,
                        organization.practice_id,
                        row.name,
                        row.color,
                        i64::from(row.is_hidden),
                        i64::from(row.is_emergency),
                        row.provider_role,
                        default_minutes,
                        exam_minutes,
                        procedure_code_id,
                    ],
                )?;
                let mut linked_operatories = BTreeSet::new();
                for operatory_source_id in &row.operatory_source_ids {
                    let Some(operatory_id) = lookup_external_id(
                        db,
                        &organization.source_system,
                        ENTITY_OPERATORY,
                        operatory_source_id,
                    )?
                    else {
                        exceptions.push(ImportException {
                            category: "appointment_type".to_string(),
                            source_table: APPOINTMENT_TYPES_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "unmapped operatory_source_id '{operatory_source_id}' in operatory_source_ids"
                            ),
                        });
                        continue;
                    };
                    if linked_operatories.insert(operatory_id.clone()) {
                        db.conn().execute(
                            "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) \
                             VALUES (?1, ?2)",
                            params![id, operatory_id],
                        )?;
                    }
                }
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_APPOINTMENT_TYPE,
                    &row.source_id,
                    &id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_APPOINTMENT_TYPES,
                    "appointment_type",
                    &id,
                    None,
                    command,
                )?;
                summary.add(keys::APPOINTMENT_TYPES, 1);
            }
            Ok(format!("{} appointment types", types.len()))
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_availability(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    rules: &[AvailabilityRuleRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_AVAILABILITY,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let mut zones = OfficeZones::new();
            for (index, row) in rules.iter().enumerate() {
                let row_label = format!("row-{}", index + 1);
                let Some(office_id) = organization.office_id(&row.office_source_id) else {
                    summary.add(keys::AVAILABILITY_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "availability".to_string(),
                        source_table: AVAILABILITY_RULES_FILE.to_string(),
                        source_id: row_label,
                        reason: format!("unmapped office_source_id {}", row.office_source_id),
                    });
                    continue;
                };
                match row.kind.as_str() {
                    "working_hours" => {
                        let (column, resource_id, table) = match (
                            row.provider_source_id.as_deref(),
                            row.operatory_source_id.as_deref(),
                        ) {
                            (Some(provider_src), None) => {
                                let Some(provider_id) = lookup_external_id(
                                    db,
                                    &organization.source_system,
                                    ENTITY_PROVIDER,
                                    provider_src,
                                )?
                                else {
                                    summary.add(keys::AVAILABILITY_SKIPPED, 1);
                                    exceptions.push(ImportException {
                                        category: "availability".to_string(),
                                        source_table: AVAILABILITY_RULES_FILE.to_string(),
                                        source_id: row_label,
                                        reason: format!(
                                            "unmapped provider_source_id {provider_src}"
                                        ),
                                    });
                                    continue;
                                };
                                (
                                    Some(AvailabilityColumn::Provider),
                                    Some(provider_id),
                                    "provider",
                                )
                            }
                            (None, Some(operatory_src)) => {
                                let Some(operatory_id) = lookup_external_id(
                                    db,
                                    &organization.source_system,
                                    ENTITY_OPERATORY,
                                    operatory_src,
                                )?
                                else {
                                    summary.add(keys::AVAILABILITY_SKIPPED, 1);
                                    exceptions.push(ImportException {
                                        category: "availability".to_string(),
                                        source_table: AVAILABILITY_RULES_FILE.to_string(),
                                        source_id: row_label,
                                        reason: format!(
                                            "unmapped operatory_source_id {operatory_src}"
                                        ),
                                    });
                                    continue;
                                };
                                (
                                    Some(AvailabilityColumn::Operatory),
                                    Some(operatory_id),
                                    "operatory",
                                )
                            }
                            (None, None) => (None, None, "office"),
                            (Some(_), Some(_)) => continue,
                        };
                        let weekday = row.weekday.unwrap_or(0);
                        let repeat_weeks = row.repeat_weeks.unwrap_or(1);
                        let effective_from = row.effective_from.as_deref().unwrap_or("0001-01-01");
                        match (column, resource_id.as_deref()) {
                            (Some(col), Some(res_id)) => {
                                db.conn().execute(
                                &format!(
                                    "INSERT INTO availability_rule \
                                     (office_id, {}, weekday, start_time, end_time, effective_from, effective_to, repeat_weeks) \
                                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                                    col.name()
                                ),
                                params![
                                    office_id,
                                    res_id,
                                    weekday,
                                    row.start_local,
                                    row.end_local,
                                    effective_from,
                                    row.effective_to,
                                    repeat_weeks,
                                ],
                            )?;
                                commands::audit_success(
                                    db,
                                    request,
                                    IMPORT_AVAILABILITY,
                                    table,
                                    res_id,
                                    None,
                                    command,
                                )?;
                            }
                            _ => {
                                db.conn().execute(
                                "INSERT INTO availability_rule \
                                 (office_id, weekday, start_time, end_time, effective_from, effective_to, repeat_weeks) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                                params![
                                    office_id,
                                    weekday,
                                    row.start_local,
                                    row.end_local,
                                    effective_from,
                                    row.effective_to,
                                    repeat_weeks,
                                ],
                            )?;
                                commands::audit_success(
                                    db,
                                    request,
                                    IMPORT_AVAILABILITY,
                                    "office",
                                    office_id,
                                    None,
                                    command,
                                )?;
                            }
                        }
                        summary.add(keys::AVAILABILITY_RULES, 1);
                    }
                    "blockout" => {
                        let Some(operatory_src) = row.operatory_source_id.as_deref() else {
                            continue;
                        };
                        let Some(operatory_id) = lookup_external_id(
                            db,
                            &organization.source_system,
                            ENTITY_OPERATORY,
                            operatory_src,
                        )?
                        else {
                            summary.add(keys::AVAILABILITY_SKIPPED, 1);
                            exceptions.push(ImportException {
                                category: "availability".to_string(),
                                source_table: AVAILABILITY_RULES_FILE.to_string(),
                                source_id: row_label,
                                reason: format!("unmapped operatory_source_id {operatory_src}"),
                            });
                            continue;
                        };
                        let Some(date_raw) = row.date.as_deref() else {
                            continue;
                        };
                        let Ok(date) =
                            parse_iso_date(AVAILABILITY_RULES_FILE, None, "date", date_raw)
                        else {
                            continue;
                        };
                        let Ok(start_t) = parse_iso_time(
                            AVAILABILITY_RULES_FILE,
                            None,
                            "start_local",
                            &row.start_local,
                        ) else {
                            continue;
                        };
                        let Ok(end_t) = parse_iso_time(
                            AVAILABILITY_RULES_FILE,
                            None,
                            "end_local",
                            &row.end_local,
                        ) else {
                            continue;
                        };
                        let zone = zones.of(db, office_id)?;
                        let starts = resolve_wall_time(zone, date.and_time(start_t));
                        let ends = resolve_wall_time(zone, date.and_time(end_t));
                        let (Some(starts), Some(ends)) = (starts, ends) else {
                            summary.add(keys::AVAILABILITY_SKIPPED, 1);
                            exceptions.push(ImportException {
                                category: "availability".to_string(),
                                source_table: AVAILABILITY_RULES_FILE.to_string(),
                                source_id: row_label,
                                reason: "unresolvable blockout wall time".to_string(),
                            });
                            continue;
                        };
                        if starts >= ends {
                            summary.add(keys::AVAILABILITY_SKIPPED, 1);
                            exceptions.push(ImportException {
                                category: "availability".to_string(),
                                source_table: AVAILABILITY_RULES_FILE.to_string(),
                                source_id: row_label,
                                reason:
                                    "blockout ends before or at start after timezone resolution"
                                        .to_string(),
                            });
                            continue;
                        }
                        insert_reservation(
                            db,
                            command.id(),
                            &organization.source_system,
                            None,
                            office_id,
                            ReservationRole::Operatory,
                            &operatory_id,
                            starts.naive_utc(),
                            ends.naive_utc(),
                            false,
                        )?;
                        commands::audit_success(
                            db,
                            request,
                            IMPORT_AVAILABILITY,
                            "operatory",
                            &operatory_id,
                            None,
                            command,
                        )?;
                        summary.add(keys::AVAILABILITY_BLOCKOUTS, 1);
                    }
                    _ => {}
                }
            }
            Ok(format!("{} availability rules", rules.len()))
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_appointments(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    appointments: &[AppointmentRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_APPOINTMENTS,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let mut zones = OfficeZones::new();
            for row in appointments {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_APPOINTMENT,
                    &row.source_id,
                )? {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate appointment source_id skipped".to_string(),
                    });
                    continue;
                }
                let Some((patient_id, chart_id)) =
                    lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
                else {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("patient {} not imported", row.patient_source_id),
                    });
                    continue;
                };
                let Some(office_id) = organization.office_id(&row.office_source_id) else {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("unmapped office_source_id {}", row.office_source_id),
                    });
                    continue;
                };
                let operatory_id = match &row.operatory_source_id {
                    Some(op_src) => match lookup_external_id(
                        db,
                        &organization.source_system,
                        ENTITY_OPERATORY,
                        op_src,
                    )? {
                        Some(id) => Some(id),
                        None => {
                            summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                            exceptions.push(ImportException {
                                category: "appointment".to_string(),
                                source_table: APPOINTMENTS_FILE.to_string(),
                                source_id: row.source_id.clone(),
                                reason: format!("unmapped operatory_source_id {op_src}"),
                            });
                            continue;
                        }
                    },
                    None => None,
                };
                let appointment_type_id = match &row.appointment_type_source_id {
                    Some(type_src) => lookup_external_id(
                        db,
                        &organization.source_system,
                        ENTITY_APPOINTMENT_TYPE,
                        type_src,
                    )?,
                    None => None,
                };
                let folded = match fold_bundle_events(&row.events) {
                    Ok(state) => state,
                    Err(reason) => {
                        summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                        exceptions.push(ImportException {
                            category: "appointment".to_string(),
                            source_table: APPOINTMENTS_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason,
                        });
                        continue;
                    }
                };
                if folded.status.as_str() != row.status
                    || folded.confirmation.as_str() != row.confirmation
                    || flow_column(folded.flow) != row.flow
                {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!(
                            "folded state ({}, {}, {}) disagrees with declared ({}, {}, {})",
                            folded.status.as_str(),
                            folded.confirmation.as_str(),
                            flow_column(folded.flow),
                            row.status,
                            row.confirmation,
                            row.flow
                        ),
                    });
                    continue;
                }
                let released = row.status == "cancelled";
                if !released
                    && let (Some(type_id), Some(op_id)) =
                        (appointment_type_id.as_deref(), operatory_id.as_deref())
                    && !operatory_capable_for_type(db, type_id, op_id)?
                {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "appointment operatory not capable for its appointment_type"
                            .to_string(),
                    });
                    continue;
                }
                let zone = zones.of(db, office_id)?;
                let Ok(starts_wall) = parse_iso_local_datetime(
                    APPOINTMENTS_FILE,
                    None,
                    "starts_local",
                    &row.starts_local,
                ) else {
                    continue;
                };
                let ends_wall = starts_wall + Duration::minutes(row.duration_minutes);
                let (Some(starts_dt), Some(ends_dt)) = (
                    resolve_wall_time(zone, starts_wall),
                    resolve_wall_time(zone, ends_wall),
                ) else {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "unresolvable appointment wall time".to_string(),
                    });
                    continue;
                };
                if starts_dt >= ends_dt {
                    summary.add(keys::APPOINTMENTS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: "appointment".to_string(),
                        source_table: APPOINTMENTS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "appointment ends before or at start after timezone resolution"
                            .to_string(),
                    });
                    continue;
                }

                let appointment_id = new_ulid(db)?;
                db.conn().execute(
                "INSERT INTO appointment \
                 (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
                  start_utc_offset, end_utc_offset, status, confirmation, flow, appointment_type_id, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    appointment_id,
                    chart_id,
                    office_id,
                    local_datetime_text(starts_dt.naive_local()),
                    local_datetime_text(ends_dt.naive_local()),
                    zone.name(),
                    chrono_tz::IANA_TZDB_VERSION,
                    local_time::format_utc_offset(starts_dt.offset().fix()),
                    local_time::format_utc_offset(ends_dt.offset().fix()),
                    folded.status.as_str(),
                    folded.confirmation.as_str(),
                    flow_column(folded.flow),
                    appointment_type_id,
                    organization.source_system,
                ],
            )?;
                for event in &row.events {
                    if let Ok(occurred_utc) = parse_utc_timestamp(
                        APPOINTMENTS_FILE,
                        None,
                        "occurred_at",
                        &event.occurred_at,
                    ) {
                        schedule::insert_event_at(
                            db,
                            &appointment_id,
                            &event.event_type,
                            occurred_utc.naive_utc(),
                            request.user_id,
                            command.id(),
                        )?;
                    }
                }
                if let Some(op_id) = operatory_id.as_deref() {
                    insert_reservation(
                        db,
                        command.id(),
                        &organization.source_system,
                        Some(&appointment_id),
                        office_id,
                        ReservationRole::Operatory,
                        op_id,
                        starts_dt.naive_utc(),
                        ends_dt.naive_utc(),
                        released,
                    )?;
                }
                insert_reservation(
                    db,
                    command.id(),
                    &organization.source_system,
                    Some(&appointment_id),
                    office_id,
                    ReservationRole::Patient,
                    &patient_id,
                    starts_dt.naive_utc(),
                    ends_dt.naive_utc(),
                    released,
                )?;
                for segment in &row.provider_segments {
                    let Some(provider_id) = lookup_external_id(
                        db,
                        &organization.source_system,
                        ENTITY_PROVIDER,
                        &segment.provider_source_id,
                    )?
                    else {
                        exceptions.push(ImportException {
                            category: "appointment".to_string(),
                            source_table: APPOINTMENTS_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "unmapped provider_source_id {} in provider_segments",
                                segment.provider_source_id
                            ),
                        });
                        continue;
                    };
                    let seg_role = if segment.role == "hygienist" {
                        ReservationRole::Hygienist
                    } else {
                        ReservationRole::Dentist
                    };
                    let seg_start =
                        starts_dt.naive_utc() + Duration::minutes(segment.offset_minutes);
                    let seg_end = seg_start + Duration::minutes(segment.duration_minutes);
                    if seg_start < seg_end {
                        insert_reservation(
                            db,
                            command.id(),
                            &organization.source_system,
                            Some(&appointment_id),
                            office_id,
                            seg_role,
                            &provider_id,
                            seg_start,
                            seg_end,
                            released,
                        )?;
                    }
                }
                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_APPOINTMENT,
                    &row.source_id,
                    &appointment_id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_APPOINTMENTS,
                    "appointment",
                    &appointment_id,
                    Some(&patient_id),
                    command,
                )?;
                summary.add(keys::APPOINTMENTS, 1);
            }
            Ok(format!("{} appointments", appointments.len()))
        },
    )?;
    Ok(summary)
}

fn fold_bundle_events(events: &[AppointmentEventRow]) -> Result<VisitState, String> {
    let ctx = VisitCtx {
        is_today: true,
        completed_by_import: true,
        existing: false,
        has_visit_type: true,
        already_replaced: false,
    };
    let mut state = VisitState::initial();
    for event in events {
        let action = match event.event_type.as_str() {
            "booked" => VisitAction::Book,
            "unconfirmed" => VisitAction::Unconfirm,
            "left message" => VisitAction::LeftMessage,
            "confirmed" => VisitAction::Confirm,
            "arrived" => VisitAction::Arrive,
            "seated" => VisitAction::Seat,
            "checked out" => VisitAction::CheckOut,
            "completed" => VisitAction::Complete,
            "cancelled" => VisitAction::Cancel,
            "no-show" => VisitAction::NoShow,
            other => return Err(format!("unsupported appointment event type '{other}'")),
        };
        state = visit_state::transition(state, action, ctx).map_err(|failure| {
            format!(
                "invalid visit transition '{}': {failure:?}",
                event.event_type
            )
        })?;
    }
    Ok(state)
}

fn operatory_capable_for_type(
    db: &Db,
    appointment_type_id: &str,
    operatory_id: &str,
) -> rusqlite::Result<bool> {
    let has_restrictions: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM appointment_type_operatory WHERE appointment_type_id = ?1 LIMIT 1",
            [appointment_type_id],
            |row| row.get(0),
        )
        .optional()?;
    if has_restrictions.is_none() {
        return Ok(true);
    }
    let capable: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM appointment_type_operatory \
             WHERE appointment_type_id = ?1 AND operatory_id = ?2 LIMIT 1",
            params![appointment_type_id, operatory_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(capable.is_some())
}

fn lookup_patient_chart(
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

fn resolve_wall_time(zone: Tz, wall: NaiveDateTime) -> Option<DateTime<Tz>> {
    match zone.from_local_datetime(&wall) {
        LocalResult::Single(dt) => Some(dt),
        LocalResult::Ambiguous(earlier, _) => Some(earlier),
        LocalResult::None => (1..=180).find_map(|minute| {
            let shifted = wall + Duration::minutes(minute);
            match zone.from_local_datetime(&shifted) {
                LocalResult::Single(dt) => Some(dt),
                LocalResult::Ambiguous(earlier, _) => Some(earlier),
                LocalResult::None => None,
            }
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_reservation(
    db: &Db,
    command_id: &str,
    source_system: &str,
    appointment_id: Option<&str>,
    office_id: &str,
    role: ReservationRole,
    resource_id: &str,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
    released: bool,
) -> rusqlite::Result<()> {
    let (operatory_id, provider_id, patient_id) = match role {
        ReservationRole::Operatory => (Some(resource_id), None, None),
        ReservationRole::Patient => (None, None, Some(resource_id)),
        ReservationRole::Dentist | ReservationRole::Hygienist => (None, Some(resource_id), None),
    };
    let released_at = released.then(|| SqlInstant(db.now_utc()));
    let released_command_id = released.then_some(command_id);
    db.conn().execute(
        "INSERT INTO resource_reservation \
         (appointment_id, office_id, role, operatory_id, provider_id, patient_id, \
          starts_at, ends_at, released_at, created_command_id, released_command_id, source) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            appointment_id,
            office_id,
            role.as_str(),
            operatory_id,
            provider_id,
            patient_id,
            SqlInstant(starts_at),
            SqlInstant(ends_at),
            released_at,
            command_id,
            released_command_id,
            source_system,
        ],
    )?;
    Ok(())
}
