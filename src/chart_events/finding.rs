use rusqlite::params;

use crate::chart_events::{StoredEvent, StreamType, read_stream, targets};
use crate::clinical::finding_lifecycle::{
    self, FindingContext, FindingEvent, FindingRefusal, FindingState,
};
use crate::clinical::{self, FindingProjection, TargetProjection};
use crate::db::Db;

const TARGET_OWNER_COLUMN: &str = "finding_id";
const RESOLVED_ON_PATH: &str = "$.resolved_on";

pub(crate) fn replay(db: &Db, finding_id: &str) -> rusqlite::Result<Option<FindingProjection>> {
    read_stream(db, StreamType::Finding, finding_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, finding_id, projection, event)
        })
}

pub(super) fn project(db: &Db, finding_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let current = clinical::load_finding(db, finding_id)?;
    let earlier_targets = current
        .as_ref()
        .map(|projection| projection.targets.clone())
        .unwrap_or_default();
    let Some(next) = apply(db, finding_id, current, event)? else {
        return Ok(());
    };
    write_row(db, &next)?;
    targets::rewrite(
        db,
        TARGET_OWNER_COLUMN,
        finding_id,
        &earlier_targets,
        &next.targets,
    )
}

fn apply(
    db: &Db,
    finding_id: &str,
    previous: Option<FindingProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<FindingProjection>> {
    let finding_event = FindingEvent::parse(&event.event_type)
        .ok_or_else(|| lifecycle_error(UnknownFindingEvent))?;
    let state = previous
        .as_ref()
        .map(|finding| read_state(&finding.status))
        .transpose()?;
    let next = finding_lifecycle::transition(state, finding_event, &FindingContext)
        .map_err(lifecycle_error)?;
    let status = next.as_str().to_string();
    match finding_event {
        FindingEvent::Record => {
            let mut projection = recorded_projection(db, finding_id, event)?;
            projection.status = status;
            Ok(Some(projection))
        }
        FindingEvent::Revise => {
            let earlier = previous.ok_or_else(|| lifecycle_error(FindingRefusal::NoFinding))?;
            let revised = recorded_projection(db, finding_id, event)?;
            Ok(Some(FindingProjection {
                recorded_at: earlier.recorded_at,
                status,
                resolved_on: earlier.resolved_on,
                targets: targets::carried(earlier.targets, revised.targets),
                ..revised
            }))
        }
        FindingEvent::Resolve => {
            let earlier = previous.ok_or_else(|| lifecycle_error(FindingRefusal::NoFinding))?;
            Ok(Some(FindingProjection {
                status,
                resolved_on: payload_text(db, event, RESOLVED_ON_PATH)?,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        FindingEvent::EnterInError => {
            let earlier = previous.ok_or_else(|| lifecycle_error(FindingRefusal::NoFinding))?;
            Ok(Some(FindingProjection {
                status,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
    }
}

fn read_state(status: &str) -> rusqlite::Result<FindingState> {
    FindingState::parse(status).ok_or_else(|| lifecycle_error(UnreadableFindingStatus))
}

fn lifecycle_error(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[derive(Debug)]
struct UnknownFindingEvent;

impl std::fmt::Display for UnknownFindingEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("finding event is not a built lifecycle event")
    }
}

impl std::error::Error for UnknownFindingEvent {}

#[derive(Debug)]
struct UnreadableFindingStatus;

impl std::fmt::Display for UnreadableFindingStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("finding status is not a lifecycle state")
    }
}

impl std::error::Error for UnreadableFindingStatus {}

fn payload_text(db: &Db, event: &StoredEvent, path: &str) -> rusqlite::Result<Option<String>> {
    db.conn().query_row(
        "SELECT json_extract(?1, ?2)",
        params![event.payload, path],
        |row| row.get(0),
    )
}

fn recorded_projection(
    db: &Db,
    finding_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<FindingProjection> {
    db.conn().query_row(
        "SELECT json_extract(:payload, '$.finding_type'), \
                json_extract(:payload, '$.observed_on'), \
                json_extract(:payload, '$.material'), \
                json_extract(:payload, '$.alloy'), \
                json_extract(:payload, '$.label'), \
                json_extract(:payload, '$.missing_reason'), \
                json_type(:payload, '$.target') = 'object', \
                json_extract(:payload, '$.target.numbering_system'), \
                json_extract(:payload, '$.target.tooth'), \
                json_extract(:payload, '$.target.surfaces'), \
                json_extract(:payload, '$.target.region_kind'), \
                json_extract(:payload, '$.target.region')",
        rusqlite::named_params! { ":payload": event.payload },
        |row| {
            let has_target: bool = row.get(6)?;
            let targets = if has_target {
                vec![TargetProjection {
                    numbering_system: row.get(7)?,
                    tooth: row.get(8)?,
                    surfaces: row.get(9)?,
                    region_kind: row.get(10)?,
                    region: row.get(11)?,
                    last_event_id: event.id.clone(),
                }]
            } else {
                Vec::new()
            };
            Ok(FindingProjection {
                id: finding_id.to_string(),
                chart_id: event.chart_id.clone(),
                finding_type: row.get(0)?,
                observed_on: row.get(1)?,
                recorded_at: event.recorded_at.clone(),
                status: FindingState::Recorded.as_str().to_string(),
                material: row.get(2)?,
                alloy: row.get(3)?,
                label: row.get(4)?,
                missing_reason: row.get(5)?,
                resolved_on: None,
                last_event_id: event.id.clone(),
                targets,
            })
        },
    )
}

fn write_row(db: &Db, finding: &FindingProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO finding (id, chart_id, finding_type, observed_on, recorded_at, status, \
                              resolved_on, material, alloy, label, missing_reason, \
                              last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, finding_type = excluded.finding_type, \
           observed_on = excluded.observed_on, recorded_at = excluded.recorded_at, \
           status = excluded.status, resolved_on = excluded.resolved_on, \
           material = excluded.material, alloy = excluded.alloy, label = excluded.label, \
           missing_reason = excluded.missing_reason, last_event_id = excluded.last_event_id",
        params![
            finding.id,
            finding.chart_id,
            finding.finding_type,
            finding.observed_on,
            finding.recorded_at,
            finding.status,
            finding.resolved_on,
            finding.material,
            finding.alloy,
            finding.label,
            finding.missing_reason,
            finding.last_event_id,
        ],
    )?;
    Ok(())
}
