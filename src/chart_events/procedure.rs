use rusqlite::{OptionalExtension, params};

use crate::chart_events::{StoredEvent, StreamType, read_stream, targets};
use crate::clinical::procedure_lifecycle::{
    self, ProcedureContext, ProcedureEvent, ProcedureRefusal, ProcedureState,
};
use crate::clinical::{self, ClinicalError, ProcedureProjection, TargetProjection};
use crate::db::Db;
use crate::plans::{self, PlanItemEvent};

const TARGET_OWNER_COLUMN: &str = "procedure_id";

pub(crate) fn replay(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<ProcedureProjection>> {
    read_stream(db, StreamType::Procedure, procedure_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, procedure_id, projection, event)
        })
}

pub(super) fn project(db: &Db, procedure_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let current = clinical::load_procedure(db, procedure_id)?;
    let earlier_targets = current
        .as_ref()
        .map(|projection| projection.targets.clone())
        .unwrap_or_default();
    let Some(next) = apply(db, procedure_id, current, event)? else {
        return Ok(());
    };
    write_row(db, &next)?;
    if event.event_type == ProcedureEvent::EnterInError.as_str() {
        db.conn().execute(
            "DELETE FROM procedure_plan_item WHERE procedure_id = ?1",
            [procedure_id],
        )?;
    }
    if event.event_type == ProcedureEvent::Complete.as_str() {
        link_plan_item(db, procedure_id, event)?;
    }
    targets::rewrite(
        db,
        TARGET_OWNER_COLUMN,
        procedure_id,
        &earlier_targets,
        &next.targets,
    )
}

fn link_plan_item(db: &Db, procedure_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let Some(plan_item_id) = named_plan_item(db, event)? else {
        return Ok(());
    };
    db.conn().execute(
        "INSERT INTO procedure_plan_item (procedure_id, plan_item_id, last_event_id) \
         VALUES (?1, ?2, ?3)",
        params![procedure_id, plan_item_id, event.id],
    )?;
    Ok(())
}

fn named_plan_item(db: &Db, event: &StoredEvent) -> rusqlite::Result<Option<String>> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.plan_item_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn require_plan_completion(db: &Db, event: &StoredEvent) -> rusqlite::Result<()> {
    let Some(plan_item_id) = named_plan_item(db, event)? else {
        return Ok(());
    };
    let stored = match plans::plan_item_completion(db, &plan_item_id, &event.id) {
        Ok(stored) => stored,
        Err(ClinicalError::UnknownPlanItem) if item_was_added(db, &plan_item_id)? => return Ok(()),
        Err(error) => return Err(stored_plan_item_error(error)),
    };
    plans::transition(stored.state, PlanItemEvent::Complete, &stored.ctx)
        .map_err(lifecycle_error)?;
    Ok(())
}

fn item_was_added(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM chart_event WHERE stream_type = ?1 AND type = ?2 \
         AND json_extract(payload, '$.item_id') = ?3)",
        params![
            StreamType::TreatmentPlan.as_str(),
            plans::ITEM_ADDED_EVENT,
            plan_item_id
        ],
        |row| row.get(0),
    )
}

fn stored_plan_item_error(error: ClinicalError) -> rusqlite::Error {
    match error {
        ClinicalError::Database(error) => error,
        other => lifecycle_error(UnreadablePlanItem(other)),
    }
}

#[derive(Debug)]
struct UnreadablePlanItem(ClinicalError);

impl std::fmt::Display for UnreadablePlanItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, formatter)
    }
}

impl std::error::Error for UnreadablePlanItem {}

fn apply(
    db: &Db,
    procedure_id: &str,
    previous: Option<ProcedureProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<ProcedureProjection>> {
    let procedure_event = ProcedureEvent::parse(&event.event_type)
        .ok_or_else(|| lifecycle_error(UnknownProcedureEvent))?;
    let state = previous
        .as_ref()
        .map(|procedure| read_state(&procedure.status))
        .transpose()?;
    let next = procedure_lifecycle::transition(state, procedure_event, &ProcedureContext)
        .map_err(lifecycle_error)?;
    if procedure_event == ProcedureEvent::Complete {
        require_plan_completion(db, event)?;
    }
    let status = next.as_str().to_string();
    match procedure_event {
        ProcedureEvent::Complete => {
            let mut projection = completed_projection(db, procedure_id, event)?;
            projection.status = status;
            Ok(Some(projection))
        }
        ProcedureEvent::Revise => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ProcedureRefusal::NoProcedure))?;
            let revised = completed_projection(db, procedure_id, event)?;
            Ok(Some(ProcedureProjection {
                status,
                targets: targets::carried(earlier.targets, revised.targets),
                missing_reason: earlier.missing_reason,
                ..revised
            }))
        }
        ProcedureEvent::ReviseCause => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ProcedureRefusal::NoProcedure))?;
            Ok(Some(ProcedureProjection {
                status,
                missing_reason: stated_cause(db, event)?,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        ProcedureEvent::EnterInError => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ProcedureRefusal::NoProcedure))?;
            Ok(Some(ProcedureProjection {
                status,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
    }
}

fn stated_cause(db: &Db, event: &StoredEvent) -> rusqlite::Result<Option<String>> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.missing_reason')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn read_state(status: &str) -> rusqlite::Result<ProcedureState> {
    ProcedureState::parse(status).ok_or_else(|| lifecycle_error(UnreadableProcedureStatus))
}

fn lifecycle_error(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[derive(Debug)]
struct UnknownProcedureEvent;

impl std::fmt::Display for UnknownProcedureEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("procedure event is not a built lifecycle event")
    }
}

impl std::error::Error for UnknownProcedureEvent {}

#[derive(Debug)]
struct UnreadableProcedureStatus;

impl std::fmt::Display for UnreadableProcedureStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("procedure status is not a lifecycle state")
    }
}

impl std::error::Error for UnreadableProcedureStatus {}

fn completed_projection(
    db: &Db,
    procedure_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<ProcedureProjection> {
    db.conn().query_row(
        "SELECT json_extract(:payload, '$.procedure_code_id'), \
                json_extract(:payload, '$.code_edition'), \
                json_extract(:payload, '$.service_date'), \
                json_extract(:payload, '$.provider_id'), \
                json_extract(:payload, '$.office_id'), \
                json_extract(:payload, '$.fee_cents'), \
                json_extract(:payload, '$.material'), \
                json_extract(:payload, '$.alloy'), \
                json_type(:payload, '$.target') = 'object', \
                json_extract(:payload, '$.target.numbering_system'), \
                json_extract(:payload, '$.target.tooth'), \
                json_extract(:payload, '$.target.surfaces'), \
                json_extract(:payload, '$.target.region_kind'), \
                json_extract(:payload, '$.target.region')",
        rusqlite::named_params! { ":payload": event.payload },
        |row| {
            let has_target: bool = row.get(8)?;
            let targets = if has_target {
                vec![TargetProjection {
                    numbering_system: row.get(9)?,
                    tooth: row.get(10)?,
                    surfaces: row.get(11)?,
                    region_kind: row.get(12)?,
                    region: row.get(13)?,
                    last_event_id: event.id.clone(),
                }]
            } else {
                Vec::new()
            };
            Ok(ProcedureProjection {
                id: procedure_id.to_string(),
                chart_id: event.chart_id.clone(),
                procedure_code_id: row.get(0)?,
                code_edition: row.get(1)?,
                service_date: row.get(2)?,
                provider_id: row.get(3)?,
                office_id: row.get(4)?,
                status: ProcedureState::Completed.as_str().to_string(),
                fee_cents: row.get(5)?,
                material: row.get(6)?,
                alloy: row.get(7)?,
                missing_reason: None,
                last_event_id: event.id.clone(),
                targets,
            })
        },
    )
}

fn write_row(db: &Db, procedure: &ProcedureProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO procedure (id, chart_id, procedure_code_id, code_edition, service_date, \
                                provider_id, office_id, status, fee_cents, material, alloy, \
                                missing_reason, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, procedure_code_id = excluded.procedure_code_id, \
           code_edition = excluded.code_edition, service_date = excluded.service_date, \
           provider_id = excluded.provider_id, office_id = excluded.office_id, \
           status = excluded.status, fee_cents = excluded.fee_cents, \
           material = excluded.material, alloy = excluded.alloy, \
           missing_reason = excluded.missing_reason, last_event_id = excluded.last_event_id",
        params![
            procedure.id,
            procedure.chart_id,
            procedure.procedure_code_id,
            procedure.code_edition,
            procedure.service_date,
            procedure.provider_id,
            procedure.office_id,
            procedure.status,
            procedure.fee_cents,
            procedure.material,
            procedure.alloy,
            procedure.missing_reason,
            procedure.last_event_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn linked_plan_item(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT plan_item_id FROM procedure_plan_item WHERE procedure_id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn plan_item_has_live_procedure(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    let live: i64 = db.conn().query_row(
        "SELECT EXISTS ( \
           SELECT 1 FROM procedure_plan_item link \
           JOIN procedure ON procedure.id = link.procedure_id \
           WHERE link.plan_item_id = ?1 AND procedure.status <> ?2)",
        params![plan_item_id, clinical::ENTERED_IN_ERROR_STATUS],
        |row| row.get(0),
    )?;
    Ok(live != 0)
}

pub(crate) fn plan_item_linked_by_live_procedure_before(
    db: &Db,
    plan_item_id: &str,
    as_of_position: i64,
) -> rusqlite::Result<bool> {
    let live: i64 = db.conn().query_row(
        "SELECT EXISTS ( \
           SELECT 1 FROM procedure_plan_item link \
           JOIN chart_event completed \
             ON completed.stream_type = ?2 \
            AND completed.stream_id = link.procedure_id \
            AND completed.type = ?3 \
            AND completed.position < ?4 \
           WHERE link.plan_item_id = ?1 \
             AND NOT EXISTS ( \
               SELECT 1 FROM chart_event erroneous \
               WHERE erroneous.stream_type = ?2 \
                 AND erroneous.stream_id = link.procedure_id \
                 AND erroneous.type = ?5 \
                 AND erroneous.position < ?4))",
        params![
            plan_item_id,
            StreamType::Procedure.as_str(),
            ProcedureEvent::Complete.as_str(),
            as_of_position,
            ProcedureEvent::EnterInError.as_str(),
        ],
        |row| row.get(0),
    )?;
    Ok(live != 0)
}
