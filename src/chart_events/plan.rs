use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{StoredEvent, StreamType, creating_event_join, read_stream, targets};
use crate::clinical::procedure_lifecycle::ENTERED_IN_ERROR_STATUS;
use crate::clinical::{ProcedureState, TargetProjection, owned_targets};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::plans::{
    ACCEPTED_STATUS, ALTERNATIVES_LINKED_EVENT, AcceptanceProjection, ITEM_ACCEPTED_EVENT,
    ITEM_ADDED_EVENT, ITEM_DECLINED_EVENT, ITEM_REFERRED_SET_EVENT, PHASE_TARGETED_EVENT,
    PLAN_ITEM_OWNER_COLUMN, PROPOSED_STATUS, PhaseProjection, PlanItemContext, PlanItemEvent,
    PlanItemProjection, PlanItemState, PlanProjection, PlanVersionContext, PlanVersionEvent,
    PlanVersionProjection, PlanVersionState, QUIET_VERSION, VERSION_CREATED_EVENT,
    VERSION_UNDONE_EVENT, is_open_plan_item, stored_local, transition, transition_version,
};
use crate::visit_state::{AppointmentStatus, visit_days};

pub(super) const STREAM_NAME: &str = "treatment_plan";

pub(crate) fn count_all(db: &Db) -> rusqlite::Result<i64> {
    db.conn()
        .query_row("SELECT COUNT(*) FROM treatment_plan", [], |row| row.get(0))
}

pub(crate) fn count_active_plans(db: &Db) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COUNT(DISTINCT plan_id) FROM treatment_plan_version WHERE status = ?1",
        [PlanVersionState::Current.as_str()],
        |row| row.get(0),
    )
}

pub(crate) fn all_latest_item_decisions(db: &Db) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT plan_item_id, decision \
         FROM treatment_plan_item_acceptance \
         ORDER BY plan_item_id, position DESC",
    )?;
    let mut rows = statement.query([])?;
    let mut decisions = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let item_id: String = row.get(0)?;
        let decision: String = row.get(1)?;
        decisions.entry(item_id).or_insert(decision);
    }
    Ok(decisions)
}

pub(crate) fn replay(db: &Db, plan_id: &str) -> rusqlite::Result<Option<PlanProjection>> {
    read_stream(db, StreamType::TreatmentPlan, plan_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, plan_id, projection, event)
        })
}

pub(crate) fn load(db: &Db, plan_id: &str) -> rusqlite::Result<Option<PlanProjection>> {
    let plan: Option<(String, String)> = db
        .conn()
        .prepare_cached("SELECT chart_id, last_event_id FROM treatment_plan WHERE id = ?1")?
        .query_row([plan_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((chart_id, last_event_id)) = plan else {
        return Ok(None);
    };
    let mut statement = db.conn().prepare_cached(
        "SELECT id, version_number, label, status, last_event_id FROM treatment_plan_version \
         WHERE plan_id = ?1 ORDER BY version_number",
    )?;
    let headers = statement
        .query_map([plan_id], |row| {
            Ok(PlanVersionProjection {
                id: row.get(0)?,
                version_number: row.get(1)?,
                label: row.get(2)?,
                status: row.get(3)?,
                last_event_id: row.get(4)?,
                items: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let versions = headers
        .into_iter()
        .map(|header| {
            Ok(PlanVersionProjection {
                items: stored_items(db, &header.id)?,
                ..header
            })
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(PlanProjection {
        id: plan_id.to_string(),
        chart_id,
        last_event_id,
        versions,
        phases: stored_phases(db, plan_id)?,
    }))
}

fn stored_phases(db: &Db, plan_id: &str) -> rusqlite::Result<Vec<PhaseProjection>> {
    db.conn()
        .prepare_cached(
            "SELECT phase, target_on, last_event_id FROM treatment_plan_phase \
             WHERE plan_id = ?1 ORDER BY phase",
        )?
        .query_map([plan_id], |row| {
            Ok(PhaseProjection {
                phase: row.get(0)?,
                target_on: row.get(1)?,
                last_event_id: row.get(2)?,
            })
        })?
        .collect()
}

pub(crate) fn phase_targets(db: &Db, version_id: &str) -> rusqlite::Result<Vec<(i64, SqlDate)>> {
    db.conn()
        .prepare_cached(
            "SELECT phase.phase, phase.target_on FROM treatment_plan_version version \
             JOIN treatment_plan_phase phase ON phase.plan_id = version.plan_id \
             WHERE version.id = ?1 ORDER BY phase.phase",
        )?
        .query_map([version_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

pub(crate) fn current_plan_with_phase(
    db: &Db,
    chart_id: &str,
    phase: i64,
) -> rusqlite::Result<Option<String>> {
    let Some(version_id) =
        latest_current_version_id(db, chart_id, PlanVersionState::Current.as_str())?
    else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT version.plan_id FROM treatment_plan_version version \
             WHERE version.id = ?1 AND EXISTS ( \
               SELECT 1 FROM treatment_plan_item item \
               WHERE item.version_id = version.id AND item.phase = ?2)",
            params![version_id, phase],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn chart_id(db: &Db, plan_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart_id FROM treatment_plan WHERE id = ?1",
            [plan_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn item_chart_id(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT plan.chart_id FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE item.id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn current_plan_item_id_for_tooth(
    db: &Db,
    chart_id: &str,
    tooth: &str,
) -> rusqlite::Result<String> {
    db.conn().query_row(
        &format!(
            "SELECT item.id FROM treatment_plan_item item \
         JOIN treatment_plan_version version ON version.id = item.version_id AND version.status IN ({current}) \
         JOIN treatment_plan plan ON plan.id = version.plan_id \
         JOIN anatomical_target target ON target.plan_item_id = item.id \
         WHERE plan.chart_id = ?1 AND target.tooth = ?2",
            current = PlanVersionState::sql_list(PlanVersionState::is_current),
        ),
        params![chart_id, tooth],
        |row| row.get(0),
    )
}

pub(crate) struct EstimateInputs {
    pub version_id: String,
    pub procedure_code_id: String,
    pub office_id: String,
}

pub(crate) fn estimate_inputs(
    db: &Db,
    chart_id: &str,
    plan_item_id: &str,
) -> rusqlite::Result<EstimateInputs> {
    db.conn().query_row(
        "SELECT item.version_id, item.procedure_code_id, patient.home_office_id \
         FROM treatment_plan_item item, chart \
         JOIN patient ON patient.id = chart.patient_id \
         WHERE item.id = ?1 AND chart.id = ?2",
        params![plan_item_id, chart_id],
        |row| {
            Ok(EstimateInputs {
                version_id: row.get(0)?,
                procedure_code_id: row.get(1)?,
                office_id: row.get(2)?,
            })
        },
    )
}

pub(crate) fn item_material(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<(Option<String>, Option<String>)>> {
    db.conn()
        .query_row(
            "SELECT material, alloy FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) fn latest_current_version_id(
    db: &Db,
    chart_id: &str,
    current_status: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT version.id FROM treatment_plan plan \
                 JOIN treatment_plan_version version ON version.plan_id = plan.id \
                 {created} \
                 WHERE plan.chart_id = ?1 AND version.status = ?2 \
                 {LATEST_PLAN_ORDER} \
                 LIMIT 1",
                created = created_plan_join(),
            ),
            params![chart_id, current_status],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn latest_version_id(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT version.id FROM treatment_plan plan \
                 JOIN treatment_plan_version version ON version.plan_id = plan.id \
                 {created} \
                 WHERE plan.chart_id = ?1 \
                 {LATEST_PLAN_ORDER} \
                 LIMIT 1",
                created = created_plan_join(),
            ),
            [chart_id],
            |row| row.get(0),
        )
        .optional()
}

fn created_plan_join() -> String {
    creating_event_join("created", StreamType::TreatmentPlan, "plan.id")
}

const LATEST_PLAN_ORDER: &str = "ORDER BY created.position DESC, version.version_number DESC";

pub(crate) fn version_plan_id(db: &Db, version_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT plan_id FROM treatment_plan_version WHERE id = ?1",
            [version_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn version_status(db: &Db, version_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT status FROM treatment_plan_version WHERE id = ?1",
        [version_id],
        |row| row.get(0),
    )
}

pub(crate) struct CreatedVersionRow {
    pub event_id: String,
    pub chart_id: String,
    pub plan_id: String,
    pub version_id: String,
}

pub(crate) fn command_has_event(
    db: &Db,
    command_id: &str,
    event_type: &str,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM chart_event \
         WHERE command_id = ?1 AND stream_type = ?2 AND type = ?3)",
        params![command_id, StreamType::TreatmentPlan.as_str(), event_type],
        |row| row.get(0),
    )
}

pub(crate) fn versions_created_by(
    db: &Db,
    command_id: &str,
    event_type: &str,
) -> rusqlite::Result<Vec<CreatedVersionRow>> {
    let mut statement = db.conn().prepare(
        "SELECT id, chart_id, stream_id, json_extract(payload, '$.version_id') \
         FROM chart_event \
         WHERE command_id = ?1 AND stream_type = ?2 AND type = ?3",
    )?;
    statement
        .query_map(
            params![command_id, StreamType::TreatmentPlan.as_str(), event_type],
            |row| {
                Ok(CreatedVersionRow {
                    event_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    plan_id: row.get(2)?,
                    version_id: row.get(3)?,
                })
            },
        )?
        .collect()
}

pub(crate) fn later_event_counts(
    db: &Db,
    plan_id: &str,
    command_id: &str,
    before_event_id: Option<&str>,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM chart_event later \
         WHERE later.stream_type = ?2 AND later.stream_id = ?1 \
           AND later.stream_seq > ( \
             SELECT MAX(mine.stream_seq) FROM chart_event mine \
             WHERE mine.command_id = ?3 AND mine.stream_id = ?1 \
           ) \
           AND ( \
             ?4 IS NULL OR later.stream_seq < ( \
               SELECT ceiling.stream_seq FROM chart_event ceiling WHERE ceiling.id = ?4 \
             ) \
           ))",
        params![
            plan_id,
            StreamType::TreatmentPlan.as_str(),
            command_id,
            before_event_id
        ],
        |row| row.get(0),
    )
}

pub(crate) fn command_created_items_are_linked(
    db: &Db,
    command_id: &str,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM chart_event added \
         WHERE added.command_id = ?1 AND added.stream_type = ?2 AND added.type = ?3 \
           AND NOT EXISTS ( \
             SELECT 1 FROM chart_event earlier \
             WHERE earlier.stream_type = added.stream_type \
               AND earlier.stream_id = added.stream_id \
               AND earlier.type = added.type \
               AND json_extract(earlier.payload, '$.item_id') = \
                   json_extract(added.payload, '$.item_id') \
               AND earlier.position < added.position \
           ) \
           AND ( \
             EXISTS (SELECT 1 FROM appointment_item \
                     WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM procedure_plan_item \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM predetermination_item \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM predetermination_request_item \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM good_faith_estimate_item \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM outgoing_referral \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
             OR EXISTS (SELECT 1 FROM perio_srp_decision \
                        WHERE plan_item_id = json_extract(added.payload, '$.item_id')) \
           ))",
        params![
            command_id,
            StreamType::TreatmentPlan.as_str(),
            ITEM_ADDED_EVENT
        ],
        |row| row.get(0),
    )
}

pub(crate) fn item_is_in_group(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM treatment_plan_item item WHERE item.id = ?1 \
           AND (item.alternative_to_item_id IS NOT NULL \
                OR EXISTS (SELECT 1 FROM treatment_plan_item other \
                           WHERE other.alternative_to_item_id = item.id)))",
        [plan_item_id],
        |row| row.get(0),
    )
}

pub(crate) fn command_created_items_have_lab_case(
    db: &Db,
    command_id: &str,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM chart_event added \
         JOIN lab_case_item ON lab_case_item.plan_item_id = json_extract(added.payload, '$.item_id') \
         WHERE added.command_id = ?1 AND added.stream_type = ?2 AND added.type = ?3 \
           AND NOT EXISTS ( \
             SELECT 1 FROM chart_event earlier \
             WHERE earlier.stream_type = added.stream_type \
               AND earlier.stream_id = added.stream_id \
               AND earlier.type = added.type \
               AND json_extract(earlier.payload, '$.item_id') = \
                   json_extract(added.payload, '$.item_id') \
               AND earlier.position < added.position))",
        params![
            command_id,
            StreamType::TreatmentPlan.as_str(),
            ITEM_ADDED_EVENT
        ],
        |row| row.get(0),
    )
}

pub(crate) struct ListedPlanItem {
    pub id: String,
    pub procedure_code_id: String,
    pub label: String,
    pub phase: i64,
    pub material: Option<String>,
    pub alloy: Option<String>,
    pub status: String,
    pub referred: bool,
    pub alternative_to: Option<String>,
    pub longevity_note: Option<String>,
    pub completed: bool,
    pub recorded_at: SqlInstant,
}

pub(crate) const PLAN_ITEM_ORDER: &str = "item.phase, added.position";

fn plan_item_added_join() -> String {
    added_join("JOIN")
}

fn plan_item_added_left_join() -> String {
    added_join("LEFT JOIN")
}

pub(crate) fn procedure_plan_order_joins() -> String {
    format!(
        "LEFT JOIN procedure_plan_item link ON link.procedure_id = procedure.id \
         LEFT JOIN treatment_plan_item item ON item.id = link.plan_item_id \
         LEFT JOIN treatment_plan_version version ON version.id = item.version_id \
         {added} {created}",
        added = plan_item_added_left_join(),
        created = creating_event_join("created", StreamType::Procedure, "procedure.id"),
    )
}

pub(crate) fn procedure_plan_order() -> String {
    format!("item.id IS NULL, {PLAN_ITEM_ORDER}, created.position")
}

fn added_join(join: &str) -> String {
    format!(
        "{join} chart_event added ON added.id = ( \
           SELECT candidate.id FROM chart_event candidate \
           WHERE candidate.stream_type = '{stream}' \
             AND candidate.stream_id = version.plan_id \
             AND candidate.type = '{event}' \
             AND json_extract(candidate.payload, '$.item_id') = item.id \
             AND json_extract(candidate.payload, '$.version_id') = item.version_id \
           ORDER BY candidate.position DESC \
           LIMIT 1)",
        stream = StreamType::TreatmentPlan.as_str(),
        event = ITEM_ADDED_EVENT,
    )
}

fn first_added_recorded_at_sql(plan_id_expr: &str, item_id_expr: &str) -> String {
    format!(
        "(SELECT first_added.recorded_at FROM chart_event first_added \
          WHERE first_added.stream_type = '{stream}' \
            AND first_added.stream_id = {plan_id_expr} \
            AND first_added.type = '{event}' \
            AND json_extract(first_added.payload, '$.item_id') = {item_id_expr} \
          ORDER BY first_added.position ASC \
          LIMIT 1)",
        stream = StreamType::TreatmentPlan.as_str(),
        event = ITEM_ADDED_EVENT,
    )
}

pub(crate) fn item_recorded_at(db: &Db, plan_item_id: &str) -> rusqlite::Result<SqlInstant> {
    db.conn().query_row(
        &format!(
            "SELECT {recorded_at} \
             FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             WHERE item.id = ?1",
            recorded_at = first_added_recorded_at_sql("version.plan_id", "item.id"),
        ),
        [plan_item_id],
        |row| row.get(0),
    )
}

pub(crate) fn version_items(db: &Db, version_id: &str) -> rusqlite::Result<Vec<ListedPlanItem>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT item.id, item.procedure_code_id, \
                COALESCE(procedurecode.chart_effect, procedurecode.code), \
                item.phase, item.material, item.alloy, item.status, item.referred, \
                item.alternative_to_item_id, item.longevity_note, \
                EXISTS (SELECT 1 FROM procedure_plan_item link WHERE link.plan_item_id = item.id), \
                {recorded_at} \
         FROM treatment_plan_item item \
         JOIN procedurecode ON procedurecode.id = item.procedure_code_id \
         JOIN treatment_plan_version version ON version.id = item.version_id \
         {added} \
         WHERE item.version_id = ?1 \
         ORDER BY {PLAN_ITEM_ORDER}",
        recorded_at = first_added_recorded_at_sql("version.plan_id", "item.id"),
        added = plan_item_added_join(),
    ))?;
    statement
        .query_map([version_id], |row| {
            Ok(ListedPlanItem {
                id: row.get(0)?,
                procedure_code_id: row.get(1)?,
                label: row.get(2)?,
                phase: row.get(3)?,
                material: row.get(4)?,
                alloy: row.get(5)?,
                status: row.get(6)?,
                referred: row.get(7)?,
                alternative_to: row.get(8)?,
                longevity_note: row.get(9)?,
                completed: row.get(10)?,
                recorded_at: row.get(11)?,
            })
        })?
        .collect()
}

pub(crate) struct OptionStanding {
    id: String,
    lead: String,
    status: String,
    referred: bool,
    completed: bool,
}

impl ListedPlanItem {
    pub(crate) fn standing(&self) -> OptionStanding {
        OptionStanding {
            id: self.id.clone(),
            lead: self
                .alternative_to
                .clone()
                .unwrap_or_else(|| self.id.clone()),
            status: self.status.clone(),
            referred: self.referred,
            completed: self.completed,
        }
    }
}

fn counted_options(group: &[&OptionStanding]) -> Vec<String> {
    let done: Vec<String> = group
        .iter()
        .filter(|option| option.completed)
        .map(|option| option.id.clone())
        .collect();
    if !done.is_empty() {
        return done;
    }
    let open =
        |option: &&&OptionStanding| is_open_plan_item(false, &option.status, option.referred);
    group
        .iter()
        .find(|option| option.status == ACCEPTED_STATUS)
        .or_else(|| {
            group
                .iter()
                .find(|option| option.id == option.lead && open(option))
        })
        .or_else(|| group.iter().find(open))
        .or_else(|| group.iter().find(|option| option.id == option.lead))
        .map(|option| vec![option.id.clone()])
        .unwrap_or_default()
}

pub(crate) fn uncounted_options(items: &[OptionStanding]) -> BTreeSet<String> {
    let mut groups: BTreeMap<&str, Vec<&OptionStanding>> = BTreeMap::new();
    for item in items {
        groups.entry(item.lead.as_str()).or_default().push(item);
    }
    let mut uncounted = BTreeSet::new();
    for group in groups.into_values().filter(|group| group.len() > 1) {
        let counted = counted_options(&group);
        uncounted.extend(
            group
                .iter()
                .filter(|option| !counted.contains(&option.id))
                .map(|option| option.id.clone()),
        );
    }
    uncounted
}

pub(crate) fn completed_alongside(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    for (sibling_id, _, _) in offered_alongside(db, plan_item_id)? {
        if completion_procedure_id(db, &sibling_id)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn offered_alongside(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Vec<(String, String, bool)>> {
    db.conn()
        .prepare(
            "SELECT sibling.id, sibling.status, sibling.referred \
             FROM treatment_plan_item item \
             JOIN treatment_plan_item sibling \
               ON COALESCE(sibling.alternative_to_item_id, sibling.id) = \
                  COALESCE(item.alternative_to_item_id, item.id) \
             WHERE item.id = ?1 AND sibling.id <> item.id",
        )?
        .query_map([plan_item_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect()
}

pub(crate) fn max_version_number(db: &Db, plan_id: &str) -> rusqlite::Result<Option<i64>> {
    db.conn().query_row(
        "SELECT MAX(version_number) FROM treatment_plan_version WHERE plan_id = ?1",
        [plan_id],
        |row| row.get(0),
    )
}

pub(crate) fn version_status_matching(
    db: &Db,
    plan_id: &str,
    status: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT status FROM treatment_plan_version WHERE plan_id = ?1 AND status = ?2",
            params![plan_id, status],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) struct PlanItemRow {
    pub plan_id: String,
    pub chart_id: String,
    pub item_status: String,
    pub version_status: String,
}

pub(crate) fn item_row(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<PlanItemRow>> {
    db.conn()
        .query_row(
            "SELECT plan.id, plan.chart_id, item.status, version.status \
             FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE item.id = ?1",
            [plan_item_id],
            |row| {
                Ok(PlanItemRow {
                    plan_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    item_status: row.get(2)?,
                    version_status: row.get(3)?,
                })
            },
        )
        .optional()
}

pub(crate) struct LatestDecision {
    pub(crate) decision: String,
    pub(crate) reason: Option<String>,
    pub(crate) follow_up_on: Option<SqlDate>,
    pub(crate) decided_at: SqlInstant,
    pub(crate) decided_by: String,
}

pub(crate) fn latest_decision(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<LatestDecision>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT decision.decision, decision.reason, decision.follow_up_on, event.recorded_at, \
                event.user_id \
         FROM treatment_plan_item_acceptance decision \
         JOIN chart_event event ON event.id = decision.last_event_id \
         WHERE decision.plan_item_id = ?1 ORDER BY decision.position DESC LIMIT 1",
    )?;
    statement
        .query_row([plan_item_id], |row| {
            Ok(LatestDecision {
                decision: row.get(0)?,
                reason: row.get(1)?,
                follow_up_on: row.get(2)?,
                decided_at: row.get(3)?,
                decided_by: row.get(4)?,
            })
        })
        .optional()
}

pub(crate) fn completion_procedure_id(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<String>> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT procedure_id FROM procedure_plan_item WHERE plan_item_id = ?1")?;
    statement
        .query_row([plan_item_id], |row| row.get(0))
        .optional()
}

pub(crate) fn completion_procedures_by_plan_item(
    db: &Db,
    plan_item_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, String>> {
    if plan_item_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(plan_item_ids)?;
    let rows = db.query_cached_all(
        "SELECT plan_item_id, procedure_id FROM procedure_plan_item \
         WHERE plan_item_id IN (SELECT value FROM json_each(?1))",
        [ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    Ok(rows.into_iter().collect())
}

pub(crate) fn procedure_plan_item_id(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT plan_item_id FROM procedure_plan_item WHERE procedure_id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) struct BookedPlanItemRow {
    pub chart_id: String,
    pub procedure_code_id: String,
    pub phase: i64,
    pub recorded_at: SqlInstant,
}

pub(crate) fn booked_plan_item_row(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<BookedPlanItemRow>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT plan.chart_id, item.procedure_code_id, item.phase, {recorded_at} \
                 FROM treatment_plan_item item \
                 JOIN treatment_plan_version version ON version.id = item.version_id \
                 JOIN treatment_plan plan ON plan.id = version.plan_id \
                 WHERE item.id = ?1",
                recorded_at = first_added_recorded_at_sql("version.plan_id", "item.id"),
            ),
            [plan_item_id],
            |row| {
                Ok(BookedPlanItemRow {
                    chart_id: row.get(0)?,
                    procedure_code_id: row.get(1)?,
                    phase: row.get(2)?,
                    recorded_at: row.get(3)?,
                })
            },
        )
        .optional()
}

pub(crate) fn phase_open_items(
    db: &Db,
    chart_id: &str,
    phase: i64,
) -> rusqlite::Result<Vec<(String, String, SqlInstant)>> {
    let Some(version_id) =
        latest_current_version_id(db, chart_id, PlanVersionState::Current.as_str())?
    else {
        return Ok(Vec::new());
    };
    let mut statement = db.conn().prepare(&format!(
        "SELECT item.id, item.procedure_code_id, {recorded_at} \
         FROM treatment_plan_item item \
         JOIN treatment_plan_version version ON version.id = item.version_id \
         {added} \
         WHERE item.version_id = ?1 AND item.phase = ?2 \
           AND item.status IN (?3, ?4) AND item.referred = 0 \
           AND NOT EXISTS (SELECT 1 FROM procedure_plan_item link \
                           JOIN procedure ON procedure.id = link.procedure_id \
                           WHERE link.plan_item_id = item.id AND procedure.status <> ?5) \
         ORDER BY {PLAN_ITEM_ORDER}",
        recorded_at = first_added_recorded_at_sql("version.plan_id", "item.id"),
        added = plan_item_added_join(),
    ))?;
    statement
        .query_map(
            params![
                version_id,
                phase,
                PROPOSED_STATUS,
                ACCEPTED_STATUS,
                ENTERED_IN_ERROR_STATUS
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?
        .collect()
}

pub(crate) fn completion_date(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<NaiveDate>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT procedure.service_date FROM procedure_plan_item link \
         JOIN procedure ON procedure.id = link.procedure_id \
         WHERE link.plan_item_id = ?1",
    )?;
    let service_date: Option<SqlDate> = statement
        .query_row([plan_item_id], |row| row.get(0))
        .optional()?;
    Ok(service_date.map(|date| date.0))
}

pub(crate) fn item_targets(db: &Db, plan_item_id: &str) -> rusqlite::Result<Vec<TargetProjection>> {
    owned_targets(db, PLAN_ITEM_OWNER_COLUMN, plan_item_id)
}

pub(crate) fn version_chart_id(db: &Db, version_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT plan.chart_id FROM treatment_plan_version version \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE version.id = ?1",
            [version_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) struct ChartItemRow {
    pub id: String,
    pub phase: i64,
    pub chart_effect: Option<String>,
    pub code: String,
    pub procedure_code_id: String,
    pub material: Option<String>,
    pub alloy: Option<String>,
    pub referred: bool,
    pub open: bool,
}

pub(crate) fn chart_item_rows(db: &Db, version_id: &str) -> rusqlite::Result<Vec<ChartItemRow>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT item.id, item.phase, procedurecode.chart_effect, procedurecode.code, \
                item.procedure_code_id, item.material, item.alloy, item.referred, \
                NOT EXISTS (SELECT 1 FROM procedure_plan_item link \
                            JOIN procedure ON procedure.id = link.procedure_id \
                            WHERE link.plan_item_id = item.id AND procedure.status <> ?4) \
         FROM treatment_plan_item item \
         JOIN procedurecode ON procedurecode.id = item.procedure_code_id \
         JOIN treatment_plan_version version ON version.id = item.version_id \
         {added} \
         WHERE item.version_id = ?1 AND item.status IN (?2, ?3) \
         ORDER BY {PLAN_ITEM_ORDER}",
        added = plan_item_added_join(),
    ))?;
    statement
        .query_map(
            params![
                version_id,
                PROPOSED_STATUS,
                ACCEPTED_STATUS,
                ENTERED_IN_ERROR_STATUS
            ],
            |row| {
                Ok(ChartItemRow {
                    id: row.get(0)?,
                    phase: row.get(1)?,
                    chart_effect: row.get(2)?,
                    code: row.get(3)?,
                    procedure_code_id: row.get(4)?,
                    material: row.get(5)?,
                    alloy: row.get(6)?,
                    referred: row.get(7)?,
                    open: row.get(8)?,
                })
            },
        )?
        .collect()
}

fn visit_hides_linked_procedures(status: AppointmentStatus) -> bool {
    match status {
        AppointmentStatus::Scheduled | AppointmentStatus::Completed => true,
        AppointmentStatus::Cancelled | AppointmentStatus::NoShow => false,
    }
}

pub(crate) fn appointment_procedure_ids(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let voided = ProcedureState::sql_voided();
    let hiding = AppointmentStatus::sql_list(visit_hides_linked_procedures);
    let mut ids = procedure_ids_of(
        db,
        &format!(
            "SELECT procedure.id FROM appointment_item item \
         LEFT JOIN procedure_plan_item link ON link.plan_item_id = item.plan_item_id \
         JOIN procedure ON procedure.id = COALESCE(item.procedure_id, link.procedure_id) \
         WHERE item.appointment_id = ?1 AND procedure.status NOT IN ({voided}) \
         ORDER BY item.position"
        ),
        appointment_id,
    )?;
    let (starts_local, ends_local): (String, String) = db.conn().query_row(
        "SELECT starts_local, ends_local FROM appointment WHERE id = ?1",
        [appointment_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (first_day, last_day) =
        visit_days(stored_local(&starts_local)?, stored_local(&ends_local)?);
    let mut statement = db.conn().prepare(&format!(
        "SELECT procedure.id FROM procedure \
         JOIN appointment ON appointment.chart_id = procedure.chart_id \
         WHERE appointment.id = ?1 AND procedure.status NOT IN ({voided}) \
           AND procedure.service_date BETWEEN ?2 AND ?3 \
           AND NOT EXISTS ( \
             SELECT 1 FROM appointment_item other_item \
             JOIN appointment other_visit ON other_visit.id = other_item.appointment_id \
             WHERE other_item.procedure_id = procedure.id \
               AND other_item.appointment_id <> ?1 \
               AND other_visit.status IN ({hiding}) \
           ) \
           AND NOT EXISTS ( \
             SELECT 1 FROM procedure_plan_item link \
             JOIN appointment_item other_item ON other_item.plan_item_id = link.plan_item_id \
             JOIN appointment other_visit ON other_visit.id = other_item.appointment_id \
             WHERE link.procedure_id = procedure.id \
               AND other_item.appointment_id <> ?1 \
               AND other_visit.status IN ({hiding}) \
           ) \
         ORDER BY (SELECT MIN(position) FROM chart_event \
                   WHERE stream_type = 'procedure' AND stream_id = procedure.id)"
    ))?;
    let same_day = statement
        .query_map(
            params![appointment_id, SqlDate(first_day), SqlDate(last_day)],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in same_day {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn procedure_ids_of(db: &Db, sql: &str, appointment_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(sql)?;
    statement
        .query_map([appointment_id], |row| row.get(0))?
        .collect()
}

pub(crate) fn appointment_procedure_codes(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT procedurecode.code FROM appointment_item \
         LEFT JOIN treatment_plan_item ON treatment_plan_item.id = appointment_item.plan_item_id \
         LEFT JOIN procedure ON procedure.id = appointment_item.procedure_id \
         JOIN procedurecode ON procedurecode.id = \
              COALESCE(treatment_plan_item.procedure_code_id, procedure.procedure_code_id) \
         WHERE appointment_item.appointment_id = ?1 \
           AND COALESCE(procedure.status, '') NOT IN ({voided}) \
         ORDER BY appointment_item.position",
        voided = ProcedureState::sql_voided(),
    ))?;
    statement
        .query_map(params![appointment_id], |row| row.get(0))?
        .collect()
}

pub(crate) fn appointment_procedure_codes_by_appointment(
    db: &Db,
    appointment_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, Vec<String>>> {
    if appointment_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    let rows = db.query_cached_all(
        &format!(
            "SELECT appointment_item.appointment_id, procedurecode.code \
             FROM appointment_item \
             LEFT JOIN treatment_plan_item ON treatment_plan_item.id = appointment_item.plan_item_id \
             LEFT JOIN procedure ON procedure.id = appointment_item.procedure_id \
             JOIN procedurecode ON procedurecode.id = \
                  COALESCE(treatment_plan_item.procedure_code_id, procedure.procedure_code_id) \
             WHERE appointment_item.appointment_id IN (SELECT value FROM json_each(?1)) \
               AND COALESCE(procedure.status, '') NOT IN ({voided}) \
             ORDER BY appointment_item.appointment_id, appointment_item.position",
            voided = ProcedureState::sql_voided(),
        ),
        [ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (appointment_id, code) in rows {
        map.entry(appointment_id).or_default().push(code);
    }
    Ok(map)
}

pub(crate) struct AppointmentItemRow {
    pub appointment_id: String,
    pub chart_id: String,
    pub appointment_item_id: String,
    pub plan_item_id: Option<String>,
    pub procedure_id: Option<String>,
    pub procedure_code_id: String,
    pub code: String,
    pub target: Option<String>,
}

pub(crate) fn appointment_item_rows(
    db: &Db,
    appointment_ids: &[String],
) -> rusqlite::Result<Vec<AppointmentItemRow>> {
    if appointment_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = crate::db::to_json(appointment_ids)?;
    db.query_cached_all(
        &format!(
            "SELECT appointment.id, appointment.chart_id, appointment_item.id, \
                    appointment_item.plan_item_id, appointment_item.procedure_id, \
                    COALESCE(treatment_plan_item.procedure_code_id, procedure.procedure_code_id), \
                    procedurecode.code, \
                    (SELECT COALESCE(target.tooth, target.region) FROM anatomical_target target \
                     WHERE (appointment_item.plan_item_id IS NOT NULL \
                            AND target.plan_item_id = appointment_item.plan_item_id) \
                        OR (appointment_item.procedure_id IS NOT NULL \
                            AND target.procedure_id = appointment_item.procedure_id) \
                     ORDER BY target.id LIMIT 1) \
             FROM appointment_item \
             JOIN appointment ON appointment.id = appointment_item.appointment_id \
             LEFT JOIN treatment_plan_item ON treatment_plan_item.id = appointment_item.plan_item_id \
             LEFT JOIN procedure ON procedure.id = appointment_item.procedure_id \
             JOIN procedurecode ON procedurecode.id = \
                  COALESCE(treatment_plan_item.procedure_code_id, procedure.procedure_code_id) \
             WHERE appointment_item.appointment_id IN (SELECT value FROM json_each(?1)) \
               AND COALESCE(procedure.status, '') NOT IN ({voided}) \
             ORDER BY appointment_item.position",
            voided = ProcedureState::sql_voided(),
        ),
        [ids_json],
        |row| {
            Ok(AppointmentItemRow {
                appointment_id: row.get(0)?,
                chart_id: row.get(1)?,
                appointment_item_id: row.get(2)?,
                plan_item_id: row.get(3)?,
                procedure_id: row.get(4)?,
                procedure_code_id: row.get(5)?,
                code: row.get(6)?,
                target: row.get(7)?,
            })
        },
    )
}

pub(super) fn project(db: &Db, plan_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let earlier = load(db, plan_id)?;
    let Some(next) = apply(db, plan_id, earlier.clone(), event)? else {
        return Ok(());
    };
    write_plan(db, earlier.as_ref(), &next)
}

fn apply(
    db: &Db,
    plan_id: &str,
    previous: Option<PlanProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<PlanProjection>> {
    match (event.event_type.as_str(), previous) {
        (VERSION_CREATED_EVENT, earlier) => {
            let mut plan = earlier.unwrap_or_else(|| PlanProjection {
                id: plan_id.to_string(),
                chart_id: event.chart_id.clone(),
                last_event_id: event.id.clone(),
                versions: Vec::new(),
                phases: Vec::new(),
            });
            supersede_current(&mut plan, event)?;
            plan.versions.push(created_version(db, event)?);
            Ok(Some(plan))
        }
        (ITEM_ADDED_EVENT, Some(mut plan)) => {
            let (version_id, incoming) = added_item(db, event)?;
            let item = match detach_item(&mut plan, &incoming.id) {
                Some(mut existing) => {
                    existing.last_event_id = event.id.clone();
                    existing
                }
                None => incoming,
            };
            place_item(&mut plan, &version_id, item)?;
            Ok(Some(plan))
        }
        (ITEM_ACCEPTED_EVENT, Some(mut plan)) => {
            decide_item(db, &mut plan, event, PlanItemEvent::Accept)?;
            Ok(Some(plan))
        }
        (ITEM_DECLINED_EVENT, Some(mut plan)) => {
            decide_item(db, &mut plan, event, PlanItemEvent::Decline)?;
            Ok(Some(plan))
        }
        (ITEM_REFERRED_SET_EVENT, Some(mut plan)) => {
            set_item_referred(db, &mut plan, event)?;
            Ok(Some(plan))
        }
        (PHASE_TARGETED_EVENT, Some(mut plan)) => {
            target_phase(db, &mut plan, event)?;
            Ok(Some(plan))
        }
        (ALTERNATIVES_LINKED_EVENT, Some(mut plan)) => {
            link_alternatives(db, &mut plan, event)?;
            Ok(Some(plan))
        }
        (VERSION_UNDONE_EVENT, Some(mut plan)) => {
            undo_created_version(db, &mut plan, event)?;
            Ok(Some(plan))
        }
        (VERSION_UNDONE_EVENT, None) => Err(refused("version undo names no plan")),
        (_, unchanged) => Ok(unchanged),
    }
}

fn undo_created_version(
    db: &Db,
    plan: &mut PlanProjection,
    event: &StoredEvent,
) -> rusqlite::Result<()> {
    let version_id = undone_version_id(db, event)?;
    let index = plan
        .versions
        .iter()
        .position(|version| version.id == version_id)
        .ok_or_else(|| refused("version undo names no version"))?;
    let state = PlanVersionState::parse(&plan.versions[index].status)
        .ok_or_else(|| refused("plan version status is unknown"))?;
    let undone_command_id = undone_command_id(db, event)?;
    let later_event_counts = later_event_counts(db, &plan.id, &undone_command_id, Some(&event.id))?;
    let next = transition_version(
        state,
        PlanVersionEvent::Undo,
        PlanVersionContext { later_event_counts },
    )
    .map_err(|refusal| refused(refusal.as_str()))?;
    if next != PlanVersionState::Dropped {
        return Err(refused("plan version undo did not drop the version"));
    }
    let item_ids: Vec<String> = plan.versions[index]
        .items
        .iter()
        .map(|item| item.id.clone())
        .collect();
    let mut returning = Vec::new();
    for item_id in item_ids {
        let earlier = earlier_item_versions(db, &plan.id, &item_id, &version_id)?;
        if earlier.is_empty() {
            continue;
        }
        let Some(home) = earlier
            .into_iter()
            .find(|home| plan.versions.iter().any(|version| &version.id == home))
        else {
            return Err(refused("plan item has earlier versions but none is live"));
        };
        let Some(mut item) = detach_item(plan, &item_id) else {
            continue;
        };
        item.last_event_id = event.id.clone();
        returning.push((home, item));
    }
    let index = plan
        .versions
        .iter()
        .position(|version| version.id == version_id)
        .ok_or_else(|| refused("version undo names no version"))?;
    plan.versions.remove(index);
    for (home, item) in returning {
        place_item(plan, &home, item)?;
    }
    if let Some(previous) = plan
        .versions
        .iter_mut()
        .max_by_key(|version| version.version_number)
    {
        let state = PlanVersionState::parse(&previous.status)
            .ok_or_else(|| refused("plan version status is unknown"))?;
        let next = transition_version(state, PlanVersionEvent::Restore, QUIET_VERSION)
            .map_err(|refusal| refused(refusal.as_str()))?;
        previous.status = next.as_str().to_string();
        previous.last_event_id = event.id.clone();
    }
    plan.last_event_id = event.id.clone();
    Ok(())
}

fn undone_command_id(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.undone_command_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn earlier_item_versions(
    db: &Db,
    plan_id: &str,
    item_id: &str,
    undone_version_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT json_extract(payload, '$.version_id') FROM chart_event \
         WHERE stream_type = ?1 AND stream_id = ?2 AND type = ?3 \
           AND json_extract(payload, '$.item_id') = ?4 \
           AND json_extract(payload, '$.version_id') <> ?5 \
         ORDER BY position DESC",
    )?;
    statement
        .query_map(
            params![
                StreamType::TreatmentPlan.as_str(),
                plan_id,
                ITEM_ADDED_EVENT,
                item_id,
                undone_version_id,
            ],
            |row| row.get(0),
        )?
        .collect()
}

fn detach_item(plan: &mut PlanProjection, item_id: &str) -> Option<PlanItemProjection> {
    for version in &mut plan.versions {
        if let Some(index) = version.items.iter().position(|item| item.id == item_id) {
            return Some(version.items.remove(index));
        }
    }
    None
}

fn place_item(
    plan: &mut PlanProjection,
    version_id: &str,
    item: PlanItemProjection,
) -> rusqlite::Result<()> {
    let version = plan
        .versions
        .iter_mut()
        .find(|version| version.id == version_id)
        .ok_or_else(|| refused("plan item names no version"))?;
    version.items.push(item);
    version.items.sort_by_key(|item| item.phase);
    Ok(())
}

fn undone_version_id(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.version_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn supersede_current(plan: &mut PlanProjection, event: &StoredEvent) -> rusqlite::Result<()> {
    for version in &mut plan.versions {
        if version.status != PlanVersionState::Current.as_str() {
            continue;
        }
        let next = transition_version(
            PlanVersionState::Current,
            PlanVersionEvent::Supersede,
            QUIET_VERSION,
        )
        .map_err(|refusal| refused(refusal.as_str()))?;
        version.status = next.as_str().to_string();
        version.last_event_id = event.id.clone();
    }
    Ok(())
}

fn decide_item(
    db: &Db,
    plan: &mut PlanProjection,
    event: &StoredEvent,
    decision: PlanItemEvent,
) -> rusqlite::Result<()> {
    let item_id = accepted_item_id(db, event)?;
    let Some(version_index) = plan
        .versions
        .iter()
        .position(|version| version.items.iter().any(|item| item.id == item_id))
    else {
        return Err(refused("plan item acceptance has no item"));
    };
    let version_current = plan.versions[version_index].status == PlanVersionState::Current.as_str();
    let Some(item) = plan.versions[version_index]
        .items
        .iter_mut()
        .find(|item| item.id == item_id)
    else {
        return Err(refused("plan item acceptance has no item"));
    };
    let state =
        PlanItemState::parse(&item.status).ok_or_else(|| refused("plan item status is unknown"))?;
    let next = transition(
        state,
        decision,
        &PlanItemContext {
            version_current,
            live_procedure_linked: false,
        },
    )
    .map_err(|refusal| refused(refusal.as_str()))?;
    item.status = next.as_str().to_string();
    item.last_event_id = event.id.clone();
    let (reason, follow_up_on, estimate_id) = db.conn().query_row(
        "SELECT json_extract(?1, '$.reason'), json_extract(?1, '$.follow_up_on'), \
                json_extract(?1, '$.estimate_id')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    item.acceptances.push(AcceptanceProjection {
        decision: next.as_str().to_string(),
        reason,
        follow_up_on,
        estimate_id,
        last_event_id: event.id.clone(),
    });
    Ok(())
}

fn set_item_referred(
    db: &Db,
    plan: &mut PlanProjection,
    event: &StoredEvent,
) -> rusqlite::Result<()> {
    let (item_id, referred): (String, bool) = db.conn().query_row(
        "SELECT json_extract(?1, '$.item_id'), json_extract(?1, '$.referred')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some(item) = plan
        .versions
        .iter_mut()
        .flat_map(|version| version.items.iter_mut())
        .find(|item| item.id == item_id)
    else {
        return Err(refused("plan item referral has no item"));
    };
    item.referred = referred;
    item.last_event_id = event.id.clone();
    Ok(())
}

fn target_phase(db: &Db, plan: &mut PlanProjection, event: &StoredEvent) -> rusqlite::Result<()> {
    let (phase, target_on): (i64, Option<String>) = db.conn().query_row(
        "SELECT json_extract(?1, '$.phase'), json_extract(?1, '$.target_on')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    plan.phases.retain(|existing| existing.phase != phase);
    if let Some(target_on) = target_on {
        plan.phases.push(PhaseProjection {
            phase,
            target_on,
            last_event_id: event.id.clone(),
        });
        plan.phases.sort_by_key(|existing| existing.phase);
    }
    Ok(())
}

fn link_alternatives(
    db: &Db,
    plan: &mut PlanProjection,
    event: &StoredEvent,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT item.value, note.value FROM json_each(?1, '$.item_ids') item \
         LEFT JOIN json_each(?1, '$.longevity_notes') note ON note.key = item.key \
         ORDER BY item.key",
    )?;
    let entries = statement
        .query_map([&event.payload], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let lead = entries
        .first()
        .map(|(item_id, _)| item_id.clone())
        .ok_or_else(|| refused("alternatives name no items"))?;
    for (item_id, note) in entries {
        let Some(item) = plan
            .versions
            .iter_mut()
            .flat_map(|version| version.items.iter_mut())
            .find(|item| item.id == item_id)
        else {
            return Err(refused("plan alternative has no item"));
        };
        item.alternative_to = (item_id != lead).then(|| lead.clone());
        item.longevity_note = note;
        item.last_event_id = event.id.clone();
    }
    Ok(())
}

fn refused(reason: &'static str) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(reason.to_string())
}

fn created_version(db: &Db, event: &StoredEvent) -> rusqlite::Result<PlanVersionProjection> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.version_id'), json_extract(?1, '$.version_number'), \
                json_extract(?1, '$.label')",
        [&event.payload],
        |row| {
            Ok(PlanVersionProjection {
                id: row.get(0)?,
                version_number: row.get(1)?,
                label: row.get(2)?,
                status: PlanVersionState::Current.as_str().to_string(),
                last_event_id: event.id.clone(),
                items: Vec::new(),
            })
        },
    )
}

fn added_item(db: &Db, event: &StoredEvent) -> rusqlite::Result<(String, PlanItemProjection)> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.version_id'), json_extract(?1, '$.item_id'), \
                json_extract(?1, '$.procedure_code_id'), json_extract(?1, '$.phase'), \
                json_extract(?1, '$.material'), json_extract(?1, '$.alloy'), \
                json_type(?1, '$.target') = 'object', \
                json_extract(?1, '$.target.numbering_system'), \
                json_extract(?1, '$.target.tooth'), \
                json_extract(?1, '$.target.surfaces'), \
                json_extract(?1, '$.target.region_kind'), \
                json_extract(?1, '$.target.region')",
        [&event.payload],
        |row| {
            let has_target: Option<bool> = row.get(6)?;
            let targets = if has_target == Some(true) {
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
            Ok((
                row.get(0)?,
                PlanItemProjection {
                    id: row.get(1)?,
                    procedure_code_id: row.get(2)?,
                    phase: row.get(3)?,
                    status: PROPOSED_STATUS.to_string(),
                    material: row.get(4)?,
                    alloy: row.get(5)?,
                    referred: false,
                    alternative_to: None,
                    longevity_note: None,
                    last_event_id: event.id.clone(),
                    acceptances: Vec::new(),
                    targets,
                },
            ))
        },
    )
}

fn accepted_item_id(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.item_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn stored_items(db: &Db, version_id: &str) -> rusqlite::Result<Vec<PlanItemProjection>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT item.id, item.procedure_code_id, item.phase, item.status, item.material, \
                item.alloy, item.referred, item.alternative_to_item_id, item.longevity_note, \
                item.last_event_id \
         FROM treatment_plan_item item \
         JOIN treatment_plan_version version ON version.id = item.version_id \
         {added} \
         WHERE item.version_id = ?1 \
         ORDER BY {PLAN_ITEM_ORDER}",
        added = plan_item_added_join(),
    ))?;
    let headers = statement
        .query_map([version_id], |row| {
            Ok(PlanItemProjection {
                id: row.get(0)?,
                procedure_code_id: row.get(1)?,
                phase: row.get(2)?,
                status: row.get(3)?,
                material: row.get(4)?,
                alloy: row.get(5)?,
                referred: row.get(6)?,
                alternative_to: row.get(7)?,
                longevity_note: row.get(8)?,
                last_event_id: row.get(9)?,
                acceptances: Vec::new(),
                targets: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    headers
        .into_iter()
        .map(|header| {
            Ok(PlanItemProjection {
                acceptances: stored_acceptances(db, &header.id)?,
                targets: item_targets(db, &header.id)?,
                ..header
            })
        })
        .collect()
}

fn stored_acceptances(db: &Db, plan_item_id: &str) -> rusqlite::Result<Vec<AcceptanceProjection>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT decision, reason, follow_up_on, estimate_id, last_event_id \
         FROM treatment_plan_item_acceptance \
         WHERE plan_item_id = ?1 ORDER BY position",
    )?;
    statement
        .query_map([plan_item_id], |row| {
            Ok(AcceptanceProjection {
                decision: row.get(0)?,
                reason: row.get(1)?,
                follow_up_on: row.get(2)?,
                estimate_id: row.get(3)?,
                last_event_id: row.get(4)?,
            })
        })?
        .collect()
}

fn write_plan(
    db: &Db,
    earlier: Option<&PlanProjection>,
    next: &PlanProjection,
) -> rusqlite::Result<()> {
    let header_changed = earlier.is_none_or(|plan| {
        (&plan.chart_id, &plan.last_event_id) != (&next.chart_id, &next.last_event_id)
    });
    if header_changed {
        write_plan_row(db, next)?;
    }
    rehome_items(db, earlier, next)?;
    if let Some(earlier) = earlier {
        for version in &earlier.versions {
            if next
                .versions
                .iter()
                .all(|candidate| candidate.id != version.id)
            {
                delete_version(db, &version.id)?;
            }
        }
    }
    for version in &next.versions {
        write_version(db, &next.id, earlier, version)?;
    }
    write_phases(db, earlier, next)
}

fn write_phases(
    db: &Db,
    earlier: Option<&PlanProjection>,
    next: &PlanProjection,
) -> rusqlite::Result<()> {
    let before = earlier
        .map(|plan| plan.phases.as_slice())
        .unwrap_or_default();
    for cleared in before
        .iter()
        .filter(|phase| next.phases.iter().all(|kept| kept.phase != phase.phase))
    {
        db.conn().execute(
            "DELETE FROM treatment_plan_phase WHERE plan_id = ?1 AND phase = ?2",
            params![next.id, cleared.phase],
        )?;
    }
    for set in next.phases.iter().filter(|phase| !before.contains(phase)) {
        db.conn().execute(
            "INSERT INTO treatment_plan_phase (plan_id, phase, target_on, last_event_id) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (plan_id, phase) DO UPDATE SET \
               target_on = excluded.target_on, last_event_id = excluded.last_event_id",
            params![next.id, set.phase, set.target_on, set.last_event_id],
        )?;
    }
    Ok(())
}

fn rehome_items(
    db: &Db,
    earlier: Option<&PlanProjection>,
    next: &PlanProjection,
) -> rusqlite::Result<()> {
    let Some(earlier) = earlier else {
        return Ok(());
    };
    for version in &earlier.versions {
        if next
            .versions
            .iter()
            .any(|candidate| candidate.id == version.id)
        {
            continue;
        }
        for item in &version.items {
            let Some((home_id, next_item)) = item_home(next, &item.id) else {
                continue;
            };
            write_item(db, home_id, Some(item), next_item)?;
        }
    }
    Ok(())
}

fn item_home<'a>(
    plan: &'a PlanProjection,
    item_id: &str,
) -> Option<(&'a str, &'a PlanItemProjection)> {
    plan.versions.iter().find_map(|version| {
        version
            .items
            .iter()
            .find(|item| item.id == item_id)
            .map(|item| (version.id.as_str(), item))
    })
}

fn delete_version(db: &Db, version_id: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "DELETE FROM anatomical_target WHERE plan_item_id IN \
         (SELECT id FROM treatment_plan_item WHERE version_id = ?1)",
        [version_id],
    )?;
    db.conn().execute(
        "DELETE FROM treatment_plan_item_acceptance WHERE plan_item_id IN \
         (SELECT id FROM treatment_plan_item WHERE version_id = ?1)",
        [version_id],
    )?;
    db.conn().execute(
        "DELETE FROM treatment_plan_item WHERE version_id = ?1",
        [version_id],
    )?;
    db.conn().execute(
        "DELETE FROM treatment_plan_version WHERE id = ?1",
        [version_id],
    )?;
    Ok(())
}

fn write_version(
    db: &Db,
    plan_id: &str,
    earlier: Option<&PlanProjection>,
    next: &PlanVersionProjection,
) -> rusqlite::Result<()> {
    let earlier_version = earlier.and_then(|plan| {
        plan.versions
            .iter()
            .find(|candidate| candidate.id == next.id)
    });
    let header_changed = earlier_version.is_none_or(|version| {
        (
            version.version_number,
            &version.label,
            &version.status,
            &version.last_event_id,
        ) != (
            next.version_number,
            &next.label,
            &next.status,
            &next.last_event_id,
        )
    });
    if header_changed {
        write_version_row(db, plan_id, next)?;
    }
    for item in &next.items {
        let earlier_item = earlier.and_then(|plan| {
            plan.versions
                .iter()
                .flat_map(|version| version.items.iter())
                .find(|candidate| candidate.id == item.id)
        });
        write_item(db, &next.id, earlier_item, item)?;
    }
    Ok(())
}

fn write_item(
    db: &Db,
    version_id: &str,
    earlier: Option<&PlanItemProjection>,
    next: &PlanItemProjection,
) -> rusqlite::Result<()> {
    if earlier.is_none_or(|item| item_header_changed(item, next)) {
        write_item_row(db, version_id, next)?;
    }
    let (earlier_acceptances, earlier_targets) = earlier
        .map(|item| (item.acceptances.as_slice(), item.targets.as_slice()))
        .unwrap_or_default();
    for acceptance in next.acceptances.iter().skip(earlier_acceptances.len()) {
        write_acceptance_row(db, &next.id, acceptance)?;
    }
    targets::rewrite(
        db,
        PLAN_ITEM_OWNER_COLUMN,
        &next.id,
        earlier_targets,
        &next.targets,
    )
}

fn item_header_changed(earlier: &PlanItemProjection, next: &PlanItemProjection) -> bool {
    (
        &earlier.procedure_code_id,
        earlier.phase,
        &earlier.status,
        &earlier.material,
        &earlier.alloy,
        earlier.referred,
        &earlier.alternative_to,
        &earlier.longevity_note,
        &earlier.last_event_id,
    ) != (
        &next.procedure_code_id,
        next.phase,
        &next.status,
        &next.material,
        &next.alloy,
        next.referred,
        &next.alternative_to,
        &next.longevity_note,
        &next.last_event_id,
    )
}

fn write_plan_row(db: &Db, plan: &PlanProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO treatment_plan (id, chart_id, last_event_id) VALUES (?1, ?2, ?3) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, last_event_id = excluded.last_event_id",
        params![plan.id, plan.chart_id, plan.last_event_id],
    )?;
    Ok(())
}

fn write_version_row(
    db: &Db,
    plan_id: &str,
    version: &PlanVersionProjection,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO treatment_plan_version \
         (id, plan_id, version_number, label, status, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (id) DO UPDATE SET \
           plan_id = excluded.plan_id, version_number = excluded.version_number, \
           label = excluded.label, status = excluded.status, \
           last_event_id = excluded.last_event_id",
        params![
            version.id,
            plan_id,
            version.version_number,
            version.label,
            version.status,
            version.last_event_id,
        ],
    )?;
    Ok(())
}

fn write_item_row(db: &Db, version_id: &str, item: &PlanItemProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO treatment_plan_item \
         (id, version_id, procedure_code_id, phase, status, material, alloy, referred, \
          alternative_to_item_id, longevity_note, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
         ON CONFLICT (id) DO UPDATE SET \
           version_id = excluded.version_id, procedure_code_id = excluded.procedure_code_id, \
           phase = excluded.phase, status = excluded.status, material = excluded.material, \
           alloy = excluded.alloy, referred = excluded.referred, \
           alternative_to_item_id = excluded.alternative_to_item_id, \
           longevity_note = excluded.longevity_note, \
           last_event_id = excluded.last_event_id",
        params![
            item.id,
            version_id,
            item.procedure_code_id,
            item.phase,
            item.status,
            item.material,
            item.alloy,
            item.referred,
            item.alternative_to,
            item.longevity_note,
            item.last_event_id,
        ],
    )?;
    Ok(())
}

fn write_acceptance_row(
    db: &Db,
    plan_item_id: &str,
    acceptance: &AcceptanceProjection,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO treatment_plan_item_acceptance \
         (id, position, plan_item_id, decision, reason, follow_up_on, estimate_id, last_event_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM treatment_plan_item_acceptance), \
                 ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            new_ulid(db)?,
            plan_item_id,
            acceptance.decision,
            acceptance.reason,
            acceptance.follow_up_on,
            acceptance.estimate_id,
            acceptance.last_event_id
        ],
    )?;
    Ok(())
}

pub(crate) fn item_procedure_code_id(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT procedure_code_id FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn item_referred(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<bool>> {
    db.conn()
        .query_row(
            "SELECT referred FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn item_chart_effect_and_tooth(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<(Option<String>, Option<String>)>> {
    let effect: Option<Option<String>> = db
        .conn()
        .query_row(
            "SELECT procedurecode.chart_effect \
             FROM treatment_plan_item item \
             JOIN procedurecode ON procedurecode.id = item.procedure_code_id \
             WHERE item.id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(chart_effect) = effect else {
        return Ok(None);
    };
    let tooth = item_targets(db, plan_item_id)?
        .into_iter()
        .find_map(|target| target.tooth);
    Ok(Some((chart_effect, tooth)))
}

pub(crate) struct WorkflowAcceptedPlanRow {
    pub item_id: String,
    pub office_id: String,
    pub patient_id: String,
    pub code: String,
    pub recorded_at: String,
}

pub(crate) fn accepted_plan_items_for_workflow(
    db: &Db,
    office_id: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<WorkflowAcceptedPlanRow>> {
    let mut stmt = db.conn().prepare(
        "SELECT i.id, p.home_office_id, p.id, pc.code, ce.recorded_at \
         FROM treatment_plan_item i \
         JOIN treatment_plan_version v ON v.id = i.version_id \
         JOIN treatment_plan tp ON tp.id = v.plan_id \
         JOIN chart c ON c.id = tp.chart_id \
         JOIN patient p ON p.id = c.patient_id \
         JOIN procedurecode pc ON pc.id = i.procedure_code_id \
         JOIN chart_event ce ON ce.id = i.last_event_id \
         WHERE i.status = ?1 \
           AND (?2 IS NULL OR p.home_office_id = ?2) \
         ORDER BY ce.recorded_at ASC \
         LIMIT ?3",
    )?;
    stmt.query_map(
        params![PlanItemState::Accepted.as_str(), office_id, limit as i64],
        |row| {
            Ok(WorkflowAcceptedPlanRow {
                item_id: row.get(0)?,
                office_id: row.get(1)?,
                patient_id: row.get(2)?,
                code: row.get(3)?,
                recorded_at: row.get(4)?,
            })
        },
    )?
    .collect()
}
