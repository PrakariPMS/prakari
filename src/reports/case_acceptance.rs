use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, StreamType};
use crate::commands::Reader;
use crate::dates::{self, date_text};
use crate::db::Db;
use crate::fee_catalog;
use crate::local_time;
use crate::permissions::Permission;
use crate::plans::{ACCEPTED_STATUS, ITEM_ADDED_EVENT, PlanItemState};
use crate::visit_state::AppointmentStatus;

use super::common::{checked_rate_basis_points, group_by_applied_filters, patient_name};
use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "case_acceptance";
const BY_PATIENTS: &str = "patients";
const BY_PATIENTS_LABEL: &str = "By patient count";
const ALL_KEY: &str = "all";
const SCHEDULED_VISIT: &str = AppointmentStatus::Scheduled.as_str();
const COMPLETED_VISIT: &str = AppointmentStatus::Completed.as_str();
const DECLINED_STATUS: &str = PlanItemState::Declined.as_str();
const PRESENTED_DOLLAR_BASIS: &str =
    "fees of plan items presented in the period, at the fee in force that day";
const ACCEPTED_DOLLAR_BASIS: &str = "of those, items whose latest decision is accepted";
const SCHEDULED_DOLLAR_BASIS: &str = "of those accepted, items on a booked or completed visit";
const PRESENTED_PATIENT_BASIS: &str = "distinct patients with a plan item presented in the period";
const ACCEPTED_PATIENT_BASIS: &str = "of those, distinct patients with an accepted item";
const SCHEDULED_PATIENT_BASIS: &str =
    "of those accepted, distinct patients with an item on a booked or completed visit";
const RATE_BASIS: &str = "accepted over presented";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'e',
    title: "Case acceptance",
    group: ReportGroup::Production,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[GroupByOption {
        value: BY_PATIENTS,
        label: BY_PATIENTS_LABEL,
    }],
    run,
};

#[derive(Clone, Copy)]
enum Basis {
    Dollars,
    Patients,
}

impl Basis {
    fn parse(text: Option<&str>) -> Result<Basis, ReportError> {
        match text {
            None => Ok(Basis::Dollars),
            Some(BY_PATIENTS) => Ok(Basis::Patients),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Basis::Dollars => "Dollars",
            Basis::Patients => "Patients",
        }
    }

    fn figure_kind(self) -> ColumnKind {
        match self {
            Basis::Dollars => ColumnKind::Money,
            Basis::Patients => ColumnKind::Count,
        }
    }

    fn figure_bases(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Basis::Dollars => (
                PRESENTED_DOLLAR_BASIS,
                ACCEPTED_DOLLAR_BASIS,
                SCHEDULED_DOLLAR_BASIS,
            ),
            Basis::Patients => (
                PRESENTED_PATIENT_BASIS,
                ACCEPTED_PATIENT_BASIS,
                SCHEDULED_PATIENT_BASIS,
            ),
        }
    }
}

struct CohortItem {
    item_id: String,
    patient_id: String,
    presented_on: NaiveDate,
    procedure_code_id: String,
    fee_cents: i64,
    decision: &'static str,
    accepted: bool,
    scheduled: bool,
}

fn columns(basis: Basis) -> Vec<Column> {
    let kind = basis.figure_kind();
    let (presented, accepted, scheduled) = basis.figure_bases();
    vec![
        Column::text("basis", "Basis"),
        Column::new("presented", "Presented", kind, Some(presented), false),
        Column::new("accepted", "Accepted", kind, Some(accepted), false),
        Column::new("scheduled", "Scheduled", kind, Some(scheduled), false),
        Column::percent("rate", "Acceptance rate", RATE_BASIS),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Presented",
            "Treatment plan items whose first presentation fell inside the period on the practice-local date, priced at the fee in force on that date. Undone plan items are left out. Mutually exclusive alternatives linked in a plan count as one option: the accepted option if one is accepted, otherwise the primary option (or highest-fee presented option). An item with no fee counts as zero dollars and still counts as a presented item and patient.",
        ),
        (
            "Accepted",
            "Of the items presented in the period, those whose latest decision is accepted.",
        ),
        (
            "Scheduled",
            "Of those accepted items, those on a scheduled or completed appointment, or completed as a procedure not entered in error.",
        ),
        (
            "Acceptance rate",
            "Accepted divided by presented, on the basis shown in the first column",
        ),
        (
            "As of",
            "Presented is fixed by the period. Accepted and scheduled are as they stand when the report is read",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn chart_patient_and_office(db: &Db, chart_id: &str) -> rusqlite::Result<(String, String)> {
    db.conn()
        .prepare_cached(
            "SELECT chart.patient_id, patient.home_office_id \
             FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
        )?
        .query_row([chart_id], |row| Ok((row.get(0)?, row.get(1)?)))
}

fn first_presented_by_item(
    db: &Db,
    plan_id: &str,
) -> rusqlite::Result<BTreeMap<String, NaiveDateTime>> {
    let mut first_seen = BTreeMap::new();
    for event in chart_events::read_stream(db, StreamType::TreatmentPlan, plan_id)? {
        if event.event_type != ITEM_ADDED_EVENT {
            continue;
        }
        let payload: serde_json::Value = crate::db::from_json(&event.payload)?;
        let item_id = payload
            .get("item_id")
            .and_then(serde_json::Value::as_str)
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?
            .to_string();
        let recorded_at =
            dates::parse_instant(&event.recorded_at).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        first_seen.entry(item_id).or_insert(recorded_at);
    }
    Ok(first_seen)
}

fn has_active_visit(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    db.conn()
        .prepare_cached(
            "SELECT EXISTS ( \
               SELECT 1 FROM appointment_item \
               JOIN appointment ON appointment.id = appointment_item.appointment_id \
               WHERE appointment_item.plan_item_id = ?1 \
                 AND appointment.status IN (?2, ?3))",
        )?
        .query_row(
            params![plan_item_id, SCHEDULED_VISIT, COMPLETED_VISIT],
            |row| row.get(0),
        )
}

fn latest_decisions_by_item(db: &Db) -> rusqlite::Result<BTreeMap<String, &'static str>> {
    let raw = chart_events::plan::all_latest_item_decisions(db)?;
    Ok(raw
        .into_iter()
        .map(|(item_id, decision)| {
            let label = match decision.as_str() {
                d if d == ACCEPTED_STATUS => "Accepted",
                d if d == DECLINED_STATUS => "Declined",
                _ => "Proposed",
            };
            (item_id, label)
        })
        .collect())
}

fn is_scheduled(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    Ok(has_active_visit(db, plan_item_id)?
        || chart_events::procedure::plan_item_has_live_procedure(db, plan_item_id)?)
}

struct PresentedOption<'a> {
    id: &'a str,
    presented_on: NaiveDate,
    procedure_code_id: &'a str,
    is_primary: bool,
    fee_cents: i64,
    decision: &'static str,
    accepted: bool,
    scheduled: bool,
}

fn option_root(item_id: &str, alt_of: &BTreeMap<&str, Option<&str>>) -> String {
    let mut current = item_id;
    let mut steps = 0usize;
    while let Some(Some(parent)) = alt_of.get(current) {
        if *parent == current || steps >= alt_of.len() {
            break;
        }
        current = parent;
        steps += 1;
    }
    current.to_string()
}

fn pick_option<'a, 'b>(group: &'a [PresentedOption<'b>]) -> Option<&'a PresentedOption<'b>> {
    if let Some(accepted) = group
        .iter()
        .filter(|option| option.accepted)
        .max_by(|left, right| {
            left.fee_cents
                .cmp(&right.fee_cents)
                .then_with(|| right.id.cmp(left.id))
        })
    {
        return Some(accepted);
    }
    group.iter().max_by(|left, right| {
        left.is_primary
            .cmp(&right.is_primary)
            .then_with(|| left.fee_cents.cmp(&right.fee_cents))
            .then_with(|| right.id.cmp(left.id))
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_plan_items(
    db: &Db,
    plan_id: &str,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
    practice_zone: chrono_tz::Tz,
    decisions: &BTreeMap<String, &'static str>,
    fee_cache: &mut BTreeMap<(String, String, NaiveDate), i64>,
    out: &mut Vec<CohortItem>,
) -> Result<(), ReportError> {
    let presented_by_item = first_presented_by_item(db, plan_id)?;
    let has_in_period = presented_by_item.values().any(|&presented_at| {
        let presented_on = local_time::date_in_zone(practice_zone, presented_at);
        (period.from..=period.to).contains(&presented_on)
    });
    if !has_in_period {
        return Ok(());
    }
    let Some(plan) = chart_events::plan::load(db, plan_id)? else {
        return Ok(());
    };
    let (patient_id, home_office_id) = chart_patient_and_office(db, &plan.chart_id)?;
    if !held.contains(&home_office_id) || !office_id.is_none_or(|office| office == home_office_id) {
        return Ok(());
    }
    let all_items: Vec<_> = plan
        .versions
        .iter()
        .flat_map(|version| &version.items)
        .collect();
    let alt_of: BTreeMap<&str, Option<&str>> = all_items
        .iter()
        .map(|item| (item.id.as_str(), item.alternative_to.as_deref()))
        .collect();
    let mut grouped: BTreeMap<String, Vec<PresentedOption<'_>>> = BTreeMap::new();
    for item in all_items {
        let Some(&presented_at) = presented_by_item.get(&item.id) else {
            continue;
        };
        let presented_on = local_time::date_in_zone(practice_zone, presented_at);
        if !(period.from..=period.to).contains(&presented_on) {
            continue;
        }
        let cache_key = (
            plan.chart_id.clone(),
            item.procedure_code_id.clone(),
            presented_on,
        );
        let fee_cents = if let Some(&cached) = fee_cache.get(&cache_key) {
            cached
        } else {
            let computed = fee_catalog::plan_item_fee_cents(
                db,
                &plan.chart_id,
                &item.procedure_code_id,
                &home_office_id,
                presented_on,
                presented_on,
            )?
            .unwrap_or(0);
            *fee_cache.entry(cache_key).or_insert(computed)
        };
        let decision = decisions.get(&item.id).copied().unwrap_or("Proposed");
        let accepted = decision == "Accepted";
        let scheduled = accepted && is_scheduled(db, &item.id)?;
        let root = option_root(&item.id, &alt_of);
        grouped.entry(root).or_default().push(PresentedOption {
            id: item.id.as_str(),
            presented_on,
            procedure_code_id: item.procedure_code_id.as_str(),
            is_primary: item.alternative_to.is_none(),
            fee_cents,
            decision,
            accepted,
            scheduled,
        });
    }
    for group in grouped.into_values() {
        if let Some(chosen) = pick_option(&group) {
            out.push(CohortItem {
                item_id: chosen.id.to_string(),
                patient_id: patient_id.clone(),
                presented_on: chosen.presented_on,
                procedure_code_id: chosen.procedure_code_id.to_string(),
                fee_cents: chosen.fee_cents,
                decision: chosen.decision,
                accepted: chosen.accepted,
                scheduled: chosen.scheduled,
            });
        }
    }
    Ok(())
}

fn cohort(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<Vec<CohortItem>, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let practice_zone = local_time::practice_zone(db, &practice_id)?;
    let from_utc = format!("{}T00:00:00Z", date_text(period.from - Days::new(2)));
    let to_utc = format!("{}T23:59:59Z", date_text(period.to + Days::new(3)));
    let plan_ids = chart_events::stream_ids_with_event_between(
        db,
        StreamType::TreatmentPlan,
        ITEM_ADDED_EVENT,
        &from_utc,
        &to_utc,
    )?;
    if plan_ids.is_empty() {
        return Ok(Vec::new());
    }
    let decisions = latest_decisions_by_item(db)?;
    let mut fee_cache = BTreeMap::new();
    let mut items = Vec::new();
    for plan_id in plan_ids {
        collect_plan_items(
            db,
            &plan_id,
            held,
            office_id,
            period,
            practice_zone,
            &decisions,
            &mut fee_cache,
            &mut items,
        )?;
    }
    Ok(items)
}

fn totals_for(basis: Basis, items: &[CohortItem]) -> (i64, i64, i64) {
    match basis {
        Basis::Dollars => {
            let presented = items.iter().map(|item| item.fee_cents).sum();
            let accepted = items
                .iter()
                .filter(|item| item.accepted)
                .map(|item| item.fee_cents)
                .sum();
            let scheduled = items
                .iter()
                .filter(|item| item.scheduled)
                .map(|item| item.fee_cents)
                .sum();
            (presented, accepted, scheduled)
        }
        Basis::Patients => {
            let presented = items
                .iter()
                .map(|item| item.patient_id.as_str())
                .collect::<BTreeSet<_>>()
                .len() as i64;
            let accepted = items
                .iter()
                .filter(|item| item.accepted)
                .map(|item| item.patient_id.as_str())
                .collect::<BTreeSet<_>>()
                .len() as i64;
            let scheduled = items
                .iter()
                .filter(|item| item.scheduled)
                .map(|item| item.patient_id.as_str())
                .collect::<BTreeSet<_>>()
                .len() as i64;
            (presented, accepted, scheduled)
        }
    }
}

fn procedure_code(db: &Db, procedure_code_id: &str) -> Result<String, ReportError> {
    let code: Option<String> = db
        .conn()
        .prepare_cached("SELECT code FROM procedurecode WHERE id = ?1")?
        .query_row([procedure_code_id], |row| row.get(0))
        .optional()?;
    Ok(code.unwrap_or_else(|| procedure_code_id.to_string()))
}

fn drill_columns() -> Vec<Column> {
    vec![
        Column::phi_text("patient", "Patient"),
        Column::date("presented", "Presented"),
        Column::text("code", "Code"),
        Column::money("fee", "Fee", PRESENTED_DOLLAR_BASIS),
        Column::text("decision", "Decision"),
        Column::text("scheduled", "Scheduled"),
    ]
}

fn build_drill(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    items: Vec<CohortItem>,
) -> Result<Report, ReportError> {
    let mut entries = Vec::with_capacity(items.len());
    let mut total_fee_cents = 0i64;
    for item in items {
        total_fee_cents += item.fee_cents;
        let patient = patient_name(db, &item.patient_id)?;
        let presented = date_text(item.presented_on);
        let code = procedure_code(db, &item.procedure_code_id)?;
        let scheduled_text = if item.scheduled { "Yes" } else { "No" };
        entries.push((
            (
                presented.clone(),
                patient.clone(),
                code.clone(),
                item.item_id.clone(),
            ),
            Row {
                key: item.item_id,
                cells: vec![
                    Cell::Text(patient),
                    Cell::Text(presented),
                    Cell::Text(code),
                    Cell::Number(item.fee_cents),
                    Cell::Text(item.decision.to_string()),
                    Cell::Text(scheduled_text.to_string()),
                ],
                drill: None,
                patient_id: Some(item.patient_id),
            },
        ));
    }
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    let rows = entries.into_iter().map(|(_, row)| row).collect();
    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · All presented items", DEF.title),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: group_by_applied_filters(&DEF, request),
        columns: drill_columns(),
        rows,
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_fee_cents),
            Cell::Empty,
            Cell::Empty,
        ]),
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let drilled = match request.drill.as_deref() {
        None => false,
        Some(ALL_KEY) => true,
        Some(_) => return Err(ReportError::Invalid("drill")),
    };
    let basis = Basis::parse(request.group_by.as_deref())?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let items = cohort(db, held, request.office_id.as_deref(), &period)?;
    if drilled {
        return build_drill(db, request, &period, items);
    }
    let (presented, accepted, scheduled) = totals_for(basis, &items);
    let rate = checked_rate_basis_points(accepted, presented, "rate")?;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: group_by_applied_filters(&DEF, request),
        columns: columns(basis),
        rows: vec![Row {
            key: ALL_KEY.to_string(),
            cells: vec![
                Cell::Text(basis.label().to_string()),
                Cell::Number(presented),
                Cell::Number(accepted),
                Cell::Number(scheduled),
                rate,
            ],
            drill: Some(ALL_KEY.to_string()),
            patient_id: None,
        }],
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
