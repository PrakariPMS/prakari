use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, Offset, TimeZone, Timelike};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::availability::AvailabilityColumn;
use crate::bundle_import::batch::{BatchCtx, BatchSpec, lookup_external_id, lookup_procedure_code};
use crate::bundle_import::core_entities::{BundleOrganization, ENTITY_OPERATORY, ENTITY_PROVIDER};
use crate::bundle_import::types::*;
use crate::bundle_import::validate::{
    parse_iso_date, parse_iso_local_datetime, parse_iso_time, parse_utc_timestamp,
};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlInstant, SqlTimeOfDay, local_datetime_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::schedule::{self, ReservationRole};
use crate::visit_state::{self, VisitAction, VisitCtx, VisitState, flow_column};

const IMPORT_APPOINTMENT_TYPES: &str = "import_bundle_appointment_types";
const IMPORT_AVAILABILITY: &str = "import_bundle_availability";
const IMPORT_APPOINTMENTS: &str = "import_bundle_appointments";

const ENTITY_APPOINTMENT_TYPE: &str = "appointment_type";
pub(crate) const ENTITY_APPOINTMENT: &str = "appointment";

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
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_APPOINTMENT_TYPES,
        category: "appointment_type",
        source_table: APPOINTMENT_TYPES_FILE,
        skipped_key: keys::APPOINTMENT_TYPES_SKIPPED,
        imported_key: keys::APPOINTMENT_TYPES,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_APPOINTMENT_TYPES,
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
            for row in types {
                import_one_appointment_type(&mut ctx, row)?;
            }
            Ok(format!("{} appointment types", types.len()))
        },
    )?;
    Ok(summary)
}

fn import_one_appointment_type(
    ctx: &mut BatchCtx<'_>,
    row: &AppointmentTypeRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_APPOINTMENT_TYPE, &row.source_id, "appointment_type")? {
        return Ok(());
    }
    let duplicate_name: Option<String> = ctx
        .db
        .conn()
        .query_row(
            "SELECT id FROM appointment_type WHERE practice_id = ?1 AND name = ?2",
            params![ctx.org.practice_id, row.name],
            |r| r.get(0),
        )
        .optional()?;
    if duplicate_name.is_some() {
        ctx.skip(
            &row.source_id,
            format!("duplicate appointment_type name '{}' skipped", row.name),
        );
        return Ok(());
    }
    let default_minutes = resolve_default_minutes(ctx, row);
    let exam_minutes = resolve_exam_minutes(ctx, row);
    let procedure_code_id = resolve_type_procedure_code(ctx, row)?;
    let id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, is_hidden, is_emergency, provider_role, \
          default_minutes, exam_minutes, procedure_code_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            ctx.org.practice_id,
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
    link_type_operatories(ctx, &id, row)?;
    ctx.finish_row(
        Some((ENTITY_APPOINTMENT_TYPE, &row.source_id)),
        "appointment_type",
        &id,
        None,
    )
}

fn resolve_default_minutes(ctx: &mut BatchCtx<'_>, row: &AppointmentTypeRow) -> Option<i64> {
    match row.default_minutes {
        Some(minutes) if minutes > 0 && minutes % 5 == 0 => Some(minutes),
        Some(minutes) => {
            ctx.warn(
                &row.source_id,
                format!(
                    "invalid default_minutes {minutes} (must be positive multiple of 5); imported as null"
                ),
            );
            None
        }
        None => None,
    }
}

fn resolve_exam_minutes(ctx: &mut BatchCtx<'_>, row: &AppointmentTypeRow) -> Option<i64> {
    match row.exam_minutes {
        Some(minutes)
            if minutes > 0
                && minutes % 5 == 0
                && row.provider_role.as_deref() == Some("hygienist") =>
        {
            Some(minutes)
        }
        Some(minutes) => {
            ctx.warn(
                &row.source_id,
                format!(
                    "invalid exam_minutes {minutes} (must be positive multiple of 5 for hygienist role); dropped"
                ),
            );
            None
        }
        None => None,
    }
}

fn resolve_type_procedure_code(
    ctx: &mut BatchCtx<'_>,
    row: &AppointmentTypeRow,
) -> rusqlite::Result<Option<String>> {
    let Some(code) = &row.procedure_code else {
        return Ok(None);
    };
    let found = lookup_procedure_code(ctx.db, &ctx.org.practice_id, code)?.map(|(id, _)| id);
    if found.is_none() {
        ctx.warn(
            &row.source_id,
            format!("unknown procedure_code '{code}'; imported as null"),
        );
    }
    Ok(found)
}

fn link_type_operatories(
    ctx: &mut BatchCtx<'_>,
    type_id: &str,
    row: &AppointmentTypeRow,
) -> rusqlite::Result<()> {
    let mut linked_operatories = BTreeSet::new();
    for operatory_source_id in &row.operatory_source_ids {
        let Some(operatory_id) = lookup_external_id(
            ctx.db,
            &ctx.org.source_system,
            ENTITY_OPERATORY,
            operatory_source_id,
        )?
        else {
            ctx.warn(
                &row.source_id,
                format!(
                    "unmapped operatory_source_id '{operatory_source_id}' in operatory_source_ids"
                ),
            );
            continue;
        };
        if linked_operatories.insert(operatory_id.clone()) {
            ctx.db.conn().execute(
                "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) \
                 VALUES (?1, ?2)",
                params![type_id, operatory_id],
            )?;
        }
    }
    Ok(())
}

pub fn import_bundle_availability(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    rules: &[AvailabilityRuleRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_AVAILABILITY,
        category: "availability",
        source_table: AVAILABILITY_RULES_FILE,
        skipped_key: keys::AVAILABILITY_SKIPPED,
        imported_key: keys::AVAILABILITY_RULES,
    };
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_AVAILABILITY,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let mut zones = OfficeZones::new();
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for (index, row) in rules.iter().enumerate() {
                let row_label = format!("row-{}", index + 1);
                let Some(office_id) =
                    ctx.require_office(&row_label, "office_source_id", &row.office_source_id)
                else {
                    continue;
                };
                match row.kind.as_str() {
                    "working_hours" => {
                        import_working_hours_rule(&mut ctx, office_id, row, &row_label)?
                    }
                    "blockout" => {
                        import_blockout_rule(&mut ctx, &mut zones, office_id, row, &row_label)?;
                    }
                    _ => {}
                }
            }
            Ok(format!("{} availability rules", rules.len()))
        },
    )?;
    Ok(summary)
}

fn import_working_hours_rule(
    ctx: &mut BatchCtx<'_>,
    office_id: &str,
    row: &AvailabilityRuleRow,
    row_label: &str,
) -> rusqlite::Result<()> {
    let target = match (
        row.provider_source_id.as_deref(),
        row.operatory_source_id.as_deref(),
    ) {
        (Some(provider_src), None) => {
            let Some(provider_id) = ctx.require_unmapped(
                row_label,
                ENTITY_PROVIDER,
                provider_src,
                "provider_source_id",
            )?
            else {
                return Ok(());
            };
            Some((AvailabilityColumn::Provider, provider_id, "provider"))
        }
        (None, Some(operatory_src)) => {
            let Some(operatory_id) = ctx.require_unmapped(
                row_label,
                ENTITY_OPERATORY,
                operatory_src,
                "operatory_source_id",
            )?
            else {
                return Ok(());
            };
            Some((AvailabilityColumn::Operatory, operatory_id, "operatory"))
        }
        (None, None) => None,
        (Some(_), Some(_)) => return Ok(()),
    };
    let (Ok(start_t), Ok(end_t)) = (
        parse_iso_time(
            AVAILABILITY_RULES_FILE,
            None,
            "start_local",
            &row.start_local,
        ),
        parse_iso_time(AVAILABILITY_RULES_FILE, None, "end_local", &row.end_local),
    ) else {
        ctx.skip(row_label, "invalid working hours time");
        return Ok(());
    };
    if (start_t.hour(), start_t.minute()) >= (end_t.hour(), end_t.minute()) {
        ctx.skip(
            row_label,
            "working hours end_local is not after start_local at minute precision",
        );
        return Ok(());
    }
    let weekday = row.weekday.unwrap_or(0);
    let repeat_weeks = row.repeat_weeks.unwrap_or(1);
    let effective_from = row.effective_from.as_deref().unwrap_or("0001-01-01");
    match target {
        Some((col, res_id, table)) => {
            ctx.db.conn().execute(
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
                    SqlTimeOfDay(start_t),
                    SqlTimeOfDay(end_t),
                    effective_from,
                    row.effective_to,
                    repeat_weeks,
                ],
            )?;
            ctx.finish_row(None, table, &res_id, None)
        }
        None => {
            ctx.db.conn().execute(
                "INSERT INTO availability_rule \
                 (office_id, weekday, start_time, end_time, effective_from, effective_to, repeat_weeks) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    office_id,
                    weekday,
                    SqlTimeOfDay(start_t),
                    SqlTimeOfDay(end_t),
                    effective_from,
                    row.effective_to,
                    repeat_weeks,
                ],
            )?;
            ctx.finish_row(None, "office", office_id, None)
        }
    }
}

fn import_blockout_rule(
    ctx: &mut BatchCtx<'_>,
    zones: &mut OfficeZones,
    office_id: &str,
    row: &AvailabilityRuleRow,
    row_label: &str,
) -> Result<(), CommandError> {
    let Some(operatory_src) = row.operatory_source_id.as_deref() else {
        return Ok(());
    };
    let Some(operatory_id) = ctx.require_unmapped(
        row_label,
        ENTITY_OPERATORY,
        operatory_src,
        "operatory_source_id",
    )?
    else {
        return Ok(());
    };
    let Some(date_raw) = row.date.as_deref() else {
        return Ok(());
    };
    let (Ok(date), Ok(start_t), Ok(end_t)) = (
        parse_iso_date(AVAILABILITY_RULES_FILE, None, "date", date_raw),
        parse_iso_time(
            AVAILABILITY_RULES_FILE,
            None,
            "start_local",
            &row.start_local,
        ),
        parse_iso_time(AVAILABILITY_RULES_FILE, None, "end_local", &row.end_local),
    ) else {
        return Ok(());
    };
    let zone = zones.of(ctx.db, office_id)?;
    let (Some(starts), Some(ends)) = (
        resolve_wall_time(zone, date.and_time(start_t)),
        resolve_wall_time(zone, date.and_time(end_t)),
    ) else {
        ctx.skip(row_label, "unresolvable blockout wall time");
        return Ok(());
    };
    if starts >= ends {
        ctx.skip(
            row_label,
            "blockout ends before or at start after timezone resolution",
        );
        return Ok(());
    }
    insert_reservation(
        ctx.db,
        ctx.command.id(),
        &ctx.org.source_system,
        None,
        office_id,
        ReservationRole::Operatory,
        &operatory_id,
        starts.naive_utc(),
        ends.naive_utc(),
        false,
    )?;
    ctx.audit("operatory", &operatory_id, None)?;
    ctx.summary.add(keys::AVAILABILITY_BLOCKOUTS, 1);
    Ok(())
}

pub fn import_bundle_appointments(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    appointments: &[AppointmentRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_APPOINTMENTS,
        category: "appointment",
        source_table: APPOINTMENTS_FILE,
        skipped_key: keys::APPOINTMENTS_SKIPPED,
        imported_key: keys::APPOINTMENTS,
    };
    let mut summary = Summary::default();
    commands::run_refusable(
        db,
        IMPORT_APPOINTMENTS,
        request,
        IMPORT,
        None,
        |db, command| -> Result<String, CommandError> {
            let mut zones = OfficeZones::new();
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for row in appointments {
                import_one_appointment(&mut ctx, &mut zones, row)?;
            }
            Ok(format!("{} appointments", appointments.len()))
        },
    )?;
    Ok(summary)
}

fn import_one_appointment(
    ctx: &mut BatchCtx<'_>,
    zones: &mut OfficeZones,
    row: &AppointmentRow,
) -> Result<(), CommandError> {
    if ctx.skip_if_duplicate(ENTITY_APPOINTMENT, &row.source_id, "appointment")? {
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let Some(office_id) =
        ctx.require_office(&row.source_id, "office_source_id", &row.office_source_id)
    else {
        return Ok(());
    };
    let operatory_id = match row.operatory_source_id.as_deref() {
        Some(op_src) => {
            let Some(id) = ctx.require_unmapped(
                &row.source_id,
                ENTITY_OPERATORY,
                op_src,
                "operatory_source_id",
            )?
            else {
                return Ok(());
            };
            Some(id)
        }
        None => None,
    };
    let appointment_type_id = ctx.optional_ref(
        ENTITY_APPOINTMENT_TYPE,
        row.appointment_type_source_id.as_deref(),
    )?;
    let Some(folded) = resolve_folded_state(ctx, row) else {
        return Ok(());
    };
    let released = row.status == "cancelled";
    if !released
        && let (Some(type_id), Some(op_id)) =
            (appointment_type_id.as_deref(), operatory_id.as_deref())
        && !operatory_capable_for_type(ctx.db, type_id, op_id)?
    {
        ctx.skip(
            &row.source_id,
            "appointment operatory not capable for its appointment_type",
        );
        return Ok(());
    }
    let Some(window) = resolve_appointment_window(ctx, zones, office_id, row)? else {
        return Ok(());
    };
    let (zone, starts_dt, ends_dt) = (window.zone, window.starts_dt, window.ends_dt);

    let appointment_id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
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
            ctx.org.source_system,
        ],
    )?;
    insert_appointment_events(ctx, &appointment_id, &row.events)?;
    if let Some(op_id) = operatory_id.as_deref() {
        insert_reservation(
            ctx.db,
            ctx.command.id(),
            &ctx.org.source_system,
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
        ctx.db,
        ctx.command.id(),
        &ctx.org.source_system,
        Some(&appointment_id),
        office_id,
        ReservationRole::Patient,
        &patient_id,
        starts_dt.naive_utc(),
        ends_dt.naive_utc(),
        released,
    )?;
    insert_appointment_provider_segments(
        ctx,
        &appointment_id,
        office_id,
        starts_dt.naive_utc(),
        released,
        row,
    )?;
    ctx.finish_row(
        Some((ENTITY_APPOINTMENT, &row.source_id)),
        "appointment",
        &appointment_id,
        Some(&patient_id),
    )?;
    Ok(())
}

fn resolve_folded_state(ctx: &mut BatchCtx<'_>, row: &AppointmentRow) -> Option<VisitState> {
    let folded = match fold_bundle_events(&row.events) {
        Ok(state) => state,
        Err(reason) => {
            ctx.skip(&row.source_id, reason);
            return None;
        }
    };
    if folded.status.as_str() != row.status
        || folded.confirmation.as_str() != row.confirmation
        || flow_column(folded.flow) != row.flow
    {
        ctx.skip(
            &row.source_id,
            format!(
                "folded state ({}, {}, {}) disagrees with declared ({}, {}, {})",
                folded.status.as_str(),
                folded.confirmation.as_str(),
                flow_column(folded.flow),
                row.status,
                row.confirmation,
                row.flow
            ),
        );
        return None;
    }
    Some(folded)
}

struct AppointmentWindow {
    zone: Tz,
    starts_dt: DateTime<Tz>,
    ends_dt: DateTime<Tz>,
}

fn resolve_appointment_window(
    ctx: &mut BatchCtx<'_>,
    zones: &mut OfficeZones,
    office_id: &str,
    row: &AppointmentRow,
) -> Result<Option<AppointmentWindow>, CommandError> {
    let zone = zones.of(ctx.db, office_id)?;
    let Ok(starts_wall) =
        parse_iso_local_datetime(APPOINTMENTS_FILE, None, "starts_local", &row.starts_local)
    else {
        return Ok(None);
    };
    let ends_wall = starts_wall + Duration::minutes(row.duration_minutes);
    let (Some(starts_dt), Some(ends_dt)) = (
        resolve_wall_time(zone, starts_wall),
        resolve_wall_time(zone, ends_wall),
    ) else {
        ctx.skip(&row.source_id, "unresolvable appointment wall time");
        return Ok(None);
    };
    if starts_dt >= ends_dt {
        ctx.skip(
            &row.source_id,
            "appointment ends before or at start after timezone resolution",
        );
        return Ok(None);
    }
    Ok(Some(AppointmentWindow {
        zone,
        starts_dt,
        ends_dt,
    }))
}

fn insert_appointment_events(
    ctx: &BatchCtx<'_>,
    appointment_id: &str,
    events: &[AppointmentEventRow],
) -> rusqlite::Result<()> {
    for event in events {
        if let Ok(occurred_utc) =
            parse_utc_timestamp(APPOINTMENTS_FILE, None, "occurred_at", &event.occurred_at)
        {
            schedule::insert_event_at(
                ctx.db,
                appointment_id,
                &event.event_type,
                occurred_utc.naive_utc(),
                ctx.request.user_id,
                ctx.command.id(),
            )?;
        }
    }
    Ok(())
}

fn insert_appointment_provider_segments(
    ctx: &mut BatchCtx<'_>,
    appointment_id: &str,
    office_id: &str,
    starts_utc: NaiveDateTime,
    released: bool,
    row: &AppointmentRow,
) -> rusqlite::Result<()> {
    for segment in &row.provider_segments {
        let Some(provider_id) = lookup_external_id(
            ctx.db,
            &ctx.org.source_system,
            ENTITY_PROVIDER,
            &segment.provider_source_id,
        )?
        else {
            ctx.warn(
                &row.source_id,
                format!(
                    "unmapped provider_source_id {} in provider_segments",
                    segment.provider_source_id
                ),
            );
            continue;
        };
        let seg_role = if segment.role == "hygienist" {
            ReservationRole::Hygienist
        } else {
            ReservationRole::Dentist
        };
        let seg_start = starts_utc + Duration::minutes(segment.offset_minutes);
        let seg_end = seg_start + Duration::minutes(segment.duration_minutes);
        if seg_start < seg_end {
            insert_reservation(
                ctx.db,
                ctx.command.id(),
                &ctx.org.source_system,
                Some(appointment_id),
                office_id,
                seg_role,
                &provider_id,
                seg_start,
                seg_end,
                released,
            )?;
        }
    }
    Ok(())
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

/// Attach an imported treatment-plan item or completed procedure to its imported appointment.
pub(super) fn attach_imported_appointment_item(
    ctx: &mut BatchCtx<'_>,
    item_source_id: &str,
    chart_id: &str,
    appointment_source_id: &str,
    plan_item_id: Option<&str>,
    procedure_id: Option<&str>,
) -> rusqlite::Result<()> {
    let Some(appointment_id) = lookup_external_id(
        ctx.db,
        &ctx.org.source_system,
        ENTITY_APPOINTMENT,
        appointment_source_id,
    )?
    else {
        ctx.warn(
            item_source_id,
            format!("unmapped appointment_source_id '{appointment_source_id}' skipped"),
        );
        return Ok(());
    };
    let appt_chart_id: Option<String> = ctx
        .db
        .conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            [&appointment_id],
            |row| row.get(0),
        )
        .optional()?;
    if appt_chart_id.as_deref() != Some(chart_id) {
        ctx.warn(
            item_source_id,
            format!("appointment_source_id '{appointment_source_id}' belongs to another patient"),
        );
        return Ok(());
    }
    let item_id = new_ulid(ctx.db)?;
    ctx.db.conn().execute(
        "INSERT INTO appointment_item (id, position, appointment_id, plan_item_id, procedure_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_item), ?2, ?3, ?4)",
        params![item_id, appointment_id, plan_item_id, procedure_id],
    )?;
    ctx.summary.add(keys::APPOINTMENT_ITEMS, 1);
    Ok(())
}
