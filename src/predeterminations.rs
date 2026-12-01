use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::chart_events::plan::ListedPlanItem;
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::documents::{self, REGISTERED_STATUS};
use crate::fee_catalog;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};

const RECORD_PREDETERMINATION: &str = "record_predetermination";
const REQUEST_PREDETERMINATION: &str = "request_predetermination";
const PREDETERMINATION_TABLE: &str = "predetermination";
const PREDETERMINATION_REQUEST_TABLE: &str = "predetermination_request";
const CURRENT_PLAN_VERSION: &str = "current";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPredetermination<'a> {
    pub patient_id: &'a str,
    pub coverage_id: &'a str,
    pub plan_item_ids: &'a [&'a str],
    pub number: &'a str,
    pub approved_cents: i64,
    pub expires_on: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPredeterminationItem<'a> {
    pub plan_item_id: &'a str,
    pub approved_cents: i64,
    pub patient_portion_cents: i64,
    pub coinsurance_pct: Option<i64>,
    pub reduction_reason: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPredeterminationRequest<'a> {
    pub patient_id: &'a str,
    pub coverage_id: &'a str,
    pub plan_item_ids: &'a [&'a str],
    pub document_ids: &'a [&'a str],
    pub narrative: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPredeterminationItem {
    pub plan_item_id: String,
    pub approved_cents: Option<i64>,
    pub patient_portion_cents: Option<i64>,
    pub coinsurance_pct: Option<i64>,
    pub reduction_reason: Option<String>,
    pub reduced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPredetermination {
    pub id: String,
    pub number: String,
    pub plan_name: String,
    pub approved_cents: i64,
    pub patient_portion_cents: Option<i64>,
    pub expires_on: NaiveDate,
    pub expired: bool,
    pub plan_item_ids: Vec<String>,
    pub items: Vec<ChartPredeterminationItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartPredeterminationRequest {
    pub id: String,
    pub carrier: String,
    pub plan_name: String,
    pub sent_on: NaiveDate,
    pub submitted_cents: i64,
    pub days_outstanding: i64,
    pub plan_item_ids: Vec<String>,
    pub document_count: i64,
}

#[derive(Debug)]
pub enum PredeterminationError {
    UnknownPatient,
    UnknownCoverage,
    UnknownRequest,
    CoverageNotInForce,
    NumberMissing,
    AmountNegative,
    NoItems,
    ItemNotOnCurrentPlan,
    ItemCompleted,
    TotalsMismatch,
    ItemsMismatch,
    CoinsuranceInvalid,
    NarrativeMissing,
    ItemHasNoFee,
    UnknownDocument,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for PredeterminationError {
    fn from(failure: rusqlite::Error) -> Self {
        PredeterminationError::Database(failure)
    }
}

impl From<ZoneError> for PredeterminationError {
    fn from(failure: ZoneError) -> Self {
        PredeterminationError::Zone(failure)
    }
}

impl From<PredeterminationError> for CommandError {
    fn from(failure: PredeterminationError) -> Self {
        match failure {
            PredeterminationError::Database(failure) => CommandError::Database(failure),
            PredeterminationError::Zone(failure) => failure.into(),
            other => CommandError::Predetermination(other),
        }
    }
}

struct Subject {
    chart_id: String,
    office_id: String,
}

pub fn record_predetermination(
    db: &Db,
    request: &CommandRequest,
    predetermination: &NewPredetermination,
) -> Result<String, CommandError> {
    record_predetermination_with_items(db, request, predetermination, None, None, &[])
}

pub fn record_predetermination_answering(
    db: &Db,
    request: &CommandRequest,
    predetermination: &NewPredetermination,
    request_id: Option<&str>,
) -> Result<String, CommandError> {
    record_predetermination_with_items(db, request, predetermination, request_id, None, &[])
}

pub fn record_predetermination_with_items(
    db: &Db,
    request: &CommandRequest,
    predetermination: &NewPredetermination,
    request_id: Option<&str>,
    patient_portion_cents: Option<i64>,
    items: &[NewPredeterminationItem],
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        RECORD_PREDETERMINATION,
        request,
        EDIT,
        Some(predetermination.patient_id),
        |db, command| {
            record(
                db,
                request,
                predetermination,
                request_id,
                patient_portion_cents,
                items,
                command.id(),
            )
        },
    )
}

fn validate_structured_items<'a>(
    item_ids: &[&str],
    approved_cents: i64,
    patient_portion_cents: Option<i64>,
    items: &'a [NewPredeterminationItem<'a>],
) -> Result<
    (
        Option<i64>,
        BTreeMap<&'a str, &'a NewPredeterminationItem<'a>>,
    ),
    PredeterminationError,
> {
    if let Some(portion) = patient_portion_cents
        && portion < 0
    {
        return Err(PredeterminationError::AmountNegative);
    }
    if items.is_empty() {
        return Ok((patient_portion_cents, BTreeMap::new()));
    }
    let mut by_id: BTreeMap<&'a str, &'a NewPredeterminationItem<'a>> = BTreeMap::new();
    let mut approved_sum: i64 = 0;
    let mut patient_sum: i64 = 0;
    for item in items {
        if item.approved_cents < 0 || item.patient_portion_cents < 0 {
            return Err(PredeterminationError::AmountNegative);
        }
        if let Some(pct) = item.coinsurance_pct
            && !(0..=100).contains(&pct)
        {
            return Err(PredeterminationError::CoinsuranceInvalid);
        }
        if !item_ids.contains(&item.plan_item_id) || by_id.contains_key(item.plan_item_id) {
            return Err(PredeterminationError::ItemsMismatch);
        }
        by_id.insert(item.plan_item_id, item);
        approved_sum += item.approved_cents;
        patient_sum += item.patient_portion_cents;
    }
    if by_id.len() != item_ids.len() {
        return Err(PredeterminationError::ItemsMismatch);
    }
    if approved_sum != approved_cents {
        return Err(PredeterminationError::TotalsMismatch);
    }
    if let Some(portion) = patient_portion_cents
        && portion != patient_sum
    {
        return Err(PredeterminationError::TotalsMismatch);
    }
    Ok((Some(patient_sum), by_id))
}

fn trimmed_reason(reason: Option<&str>) -> Option<&str> {
    reason.map(str::trim).filter(|text| !text.is_empty())
}

fn request_item_fee_cents(
    db: &Db,
    request_id: Option<&str>,
    plan_item_id: &str,
) -> rusqlite::Result<Option<i64>> {
    let Some(request_id) = request_id else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT fee_cents FROM predetermination_request_item \
             WHERE request_id = ?1 AND plan_item_id = ?2",
            params![request_id, plan_item_id],
            |row| row.get(0),
        )
        .optional()
}

fn record(
    db: &Db,
    request: &CommandRequest,
    predetermination: &NewPredetermination,
    request_id: Option<&str>,
    patient_portion_cents: Option<i64>,
    items: &[NewPredeterminationItem],
    command_id: &str,
) -> Result<String, PredeterminationError> {
    let subject = subject_of(db, predetermination.patient_id)?
        .ok_or(PredeterminationError::UnknownPatient)?;
    let today = local_time::local_today(db, &subject.office_id)?;
    let number = predetermination.number.trim();
    if number.is_empty() {
        return Err(PredeterminationError::NumberMissing);
    }
    if predetermination.approved_cents < 0 {
        return Err(PredeterminationError::AmountNegative);
    }
    if predetermination.plan_item_ids.is_empty() {
        return Err(PredeterminationError::NoItems);
    }
    let insurance_plan_id = coverage_plan(db, &subject.chart_id, predetermination.coverage_id)?
        .ok_or(PredeterminationError::UnknownCoverage)?;
    if !coverage_in_force(db, predetermination.coverage_id, today)? {
        return Err(PredeterminationError::CoverageNotInForce);
    }
    let item_ids = distinct(predetermination.plan_item_ids);
    let current_items = require_items_open_on_current_plan(db, &subject.chart_id, &item_ids)?;
    if let Some(request_id) = request_id
        && !request_is_on_chart(db, request_id, &subject.chart_id)?
    {
        return Err(PredeterminationError::UnknownRequest);
    }
    let (stored_patient_portion, structured_by_id) = validate_structured_items(
        &item_ids,
        predetermination.approved_cents,
        patient_portion_cents,
        items,
    )?;
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO predetermination \
         (id, position, chart_id, coverage_id, insurance_plan_id, number, approved_cents, \
          patient_portion_cents, issued_on, expires_on, recorded_at, command_id, request_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM predetermination), ?2, ?3, ?4, \
                 ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            subject.chart_id,
            predetermination.coverage_id,
            insurance_plan_id,
            number,
            predetermination.approved_cents,
            stored_patient_portion,
            SqlDate(today),
            SqlDate(predetermination.expires_on),
            SqlInstant(db.now_utc()),
            command_id,
            request_id,
        ],
    )?;
    for (index, item_id) in item_ids.iter().enumerate() {
        let listed = current_items
            .iter()
            .find(|candidate| candidate.id == *item_id)
            .ok_or(PredeterminationError::ItemNotOnCurrentPlan)?;
        let approved_tooth = chart_events::plan::item_targets(db, item_id)?
            .into_iter()
            .next()
            .and_then(|target| target.tooth);
        let item_date = local_time::local_date_at(db, &subject.office_id, listed.recorded_at.0)?;
        let approved_fee_cents = match request_item_fee_cents(db, request_id, item_id)? {
            Some(fee) => Some(fee),
            None => fee_catalog::plan_item_fee_cents(
                db,
                &subject.chart_id,
                &listed.procedure_code_id,
                &subject.office_id,
                today,
                item_date,
            )?,
        };
        let structured = structured_by_id.get(*item_id).copied();
        db.conn().execute(
            "INSERT INTO predetermination_item \
             (predetermination_id, plan_item_id, position, approved_cents, patient_portion_cents, \
              coinsurance_pct, reduction_reason, approved_procedure_code_id, approved_tooth, \
              approved_fee_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                item_id,
                index as i64 + 1,
                structured.map(|item| item.approved_cents),
                structured.map(|item| item.patient_portion_cents),
                structured.and_then(|item| item.coinsurance_pct),
                structured.and_then(|item| trimmed_reason(item.reduction_reason)),
                listed.procedure_code_id,
                approved_tooth,
                approved_fee_cents,
            ],
        )?;
    }
    commands::audit_success(
        db,
        request,
        RECORD_PREDETERMINATION,
        PREDETERMINATION_TABLE,
        &id,
        Some(predetermination.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn request_is_on_chart(db: &Db, request_id: &str, chart_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM predetermination_request WHERE id = ?1 AND chart_id = ?2)",
        [request_id, chart_id],
        |row| row.get(0),
    )
}

fn subject_of(db: &Db, patient_id: &str) -> rusqlite::Result<Option<Subject>> {
    let Some(chart_id) = lists::office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| {
                Ok(Subject {
                    chart_id: chart_id.clone(),
                    office_id: row.get(0)?,
                })
            },
        )
        .optional()
}

fn coverage_plan(db: &Db, chart_id: &str, coverage_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT insurance_plan_id FROM coverage WHERE id = ?1 AND chart_id = ?2",
            [coverage_id, chart_id],
            |row| row.get(0),
        )
        .optional()
}

fn coverage_in_force(db: &Db, coverage_id: &str, today: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM coverage \
         WHERE id = ?1 AND effective_from <= ?2 \
           AND (effective_to IS NULL OR ?2 < effective_to))",
        params![coverage_id, SqlDate(today)],
        |row| row.get(0),
    )
}

fn distinct<'a>(ids: &[&'a str]) -> Vec<&'a str> {
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if !seen.contains(id) {
            seen.push(id);
        }
    }
    seen
}

fn require_items_open_on_current_plan(
    db: &Db,
    chart_id: &str,
    item_ids: &[&str],
) -> Result<Vec<ListedPlanItem>, PredeterminationError> {
    let current_version =
        chart_events::plan::latest_current_version_id(db, chart_id, CURRENT_PLAN_VERSION)?
            .ok_or(PredeterminationError::ItemNotOnCurrentPlan)?;
    let current_items = chart_events::plan::version_items(db, &current_version)?;
    for item_id in item_ids {
        if !current_items.iter().any(|listed| listed.id == *item_id) {
            return Err(PredeterminationError::ItemNotOnCurrentPlan);
        }
        if chart_events::plan::completion_date(db, item_id)?.is_some() {
            return Err(PredeterminationError::ItemCompleted);
        }
    }
    Ok(current_items)
}

struct FrozenRequestItem {
    plan_item_id: String,
    procedure_code_id: String,
    code: String,
    tooth: Option<String>,
    surfaces: Option<String>,
    region: Option<String>,
    fee_cents: i64,
}

pub fn request_predetermination(
    db: &Db,
    request: &CommandRequest,
    new: &NewPredeterminationRequest,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        REQUEST_PREDETERMINATION,
        request,
        EDIT,
        Some(new.patient_id),
        |db, command| record_request(db, request, new, command.id()),
    )
}

fn record_request(
    db: &Db,
    request: &CommandRequest,
    new: &NewPredeterminationRequest,
    command_id: &str,
) -> Result<String, PredeterminationError> {
    let subject = subject_of(db, new.patient_id)?.ok_or(PredeterminationError::UnknownPatient)?;
    let today = local_time::local_today(db, &subject.office_id)?;
    let narrative = new.narrative.trim();
    if narrative.is_empty() {
        return Err(PredeterminationError::NarrativeMissing);
    }
    if new.plan_item_ids.is_empty() {
        return Err(PredeterminationError::NoItems);
    }
    let insurance_plan_id = coverage_plan(db, &subject.chart_id, new.coverage_id)?
        .ok_or(PredeterminationError::UnknownCoverage)?;
    if !coverage_in_force(db, new.coverage_id, today)? {
        return Err(PredeterminationError::CoverageNotInForce);
    }
    let item_ids = distinct(new.plan_item_ids);
    let current_items = require_items_open_on_current_plan(db, &subject.chart_id, &item_ids)?;
    let frozen_items = freeze_request_items(db, &subject, today, &item_ids, &current_items)?;
    let document_ids = distinct(new.document_ids);
    require_registered_documents(db, &subject.chart_id, &document_ids)?;
    let submitted_cents: i64 = frozen_items.iter().map(|item| item.fee_cents).sum();
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO predetermination_request \
         (id, position, chart_id, coverage_id, insurance_plan_id, sent_on, submitted_cents, \
          narrative, recorded_at, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM predetermination_request), \
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            subject.chart_id,
            new.coverage_id,
            insurance_plan_id,
            SqlDate(today),
            submitted_cents,
            narrative,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    for (index, item) in frozen_items.iter().enumerate() {
        db.conn().execute(
            "INSERT INTO predetermination_request_item \
             (request_id, plan_item_id, position, procedure_code_id, code, tooth, surfaces, \
              region, fee_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                item.plan_item_id,
                index as i64 + 1,
                item.procedure_code_id,
                item.code,
                item.tooth,
                item.surfaces,
                item.region,
                item.fee_cents,
            ],
        )?;
    }
    for (index, document_id) in document_ids.iter().enumerate() {
        db.conn().execute(
            "INSERT INTO predetermination_request_document (request_id, document_id, position) \
             VALUES (?1, ?2, ?3)",
            params![id, document_id, index as i64 + 1],
        )?;
    }
    commands::audit_success(
        db,
        request,
        REQUEST_PREDETERMINATION,
        PREDETERMINATION_REQUEST_TABLE,
        &id,
        Some(new.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn freeze_request_items(
    db: &Db,
    subject: &Subject,
    today: NaiveDate,
    item_ids: &[&str],
    current_items: &[ListedPlanItem],
) -> Result<Vec<FrozenRequestItem>, PredeterminationError> {
    let mut frozen = Vec::with_capacity(item_ids.len());
    for item_id in item_ids {
        let listed = current_items
            .iter()
            .find(|candidate| candidate.id == *item_id)
            .ok_or(PredeterminationError::ItemNotOnCurrentPlan)?;
        let code: String = db.conn().query_row(
            "SELECT code FROM procedurecode WHERE id = ?1",
            [&listed.procedure_code_id],
            |row| row.get(0),
        )?;
        let target = chart_events::plan::item_targets(db, item_id)?
            .into_iter()
            .next();
        let (tooth, surfaces, region) = match target {
            Some(target) => (target.tooth, target.surfaces, target.region),
            None => (None, None, None),
        };
        let item_date = local_time::local_date_at(db, &subject.office_id, listed.recorded_at.0)?;
        let fee_cents = fee_catalog::plan_item_fee_cents(
            db,
            &subject.chart_id,
            &listed.procedure_code_id,
            &subject.office_id,
            today,
            item_date,
        )?
        .ok_or(PredeterminationError::ItemHasNoFee)?;
        frozen.push(FrozenRequestItem {
            plan_item_id: (*item_id).to_string(),
            procedure_code_id: listed.procedure_code_id.clone(),
            code,
            tooth,
            surfaces,
            region,
            fee_cents,
        });
    }
    Ok(frozen)
}

fn require_registered_documents(
    db: &Db,
    chart_id: &str,
    document_ids: &[&str],
) -> Result<(), PredeterminationError> {
    for document_id in document_ids {
        let document = documents::load_document(db, document_id)?
            .ok_or(PredeterminationError::UnknownDocument)?;
        if document.chart_id != chart_id || document.status != REGISTERED_STATUS {
            return Err(PredeterminationError::UnknownDocument);
        }
    }
    Ok(())
}

pub(crate) fn chart_predetermination_requests(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<Vec<ChartPredeterminationRequest>> {
    let mut statement = db.conn().prepare(
        "SELECT req.id, carrier.name, insurance_plan.name, req.sent_on, \
                req.submitted_cents, \
                (SELECT COUNT(*) FROM predetermination_request_document doc \
                 WHERE doc.request_id = req.id), \
                item.plan_item_id \
         FROM predetermination_request req \
         JOIN insurance_plan ON insurance_plan.id = req.insurance_plan_id \
         JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         JOIN predetermination_request_item item ON item.request_id = req.id \
         WHERE req.chart_id = ?1 \
           AND NOT EXISTS ( \
             SELECT 1 FROM predetermination response \
             WHERE response.request_id = req.id) \
         ORDER BY req.position DESC, item.position",
    )?;
    let rows = statement
        .query_map([chart_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, SqlDate>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut requests: Vec<ChartPredeterminationRequest> = Vec::new();
    for (id, carrier, plan_name, sent_on, submitted_cents, document_count, plan_item_id) in rows {
        match requests.last_mut() {
            Some(last) if last.id == id => last.plan_item_ids.push(plan_item_id),
            _ => requests.push(ChartPredeterminationRequest {
                id,
                carrier,
                plan_name,
                sent_on: sent_on.0,
                submitted_cents,
                days_outstanding: today.signed_duration_since(sent_on.0).num_days(),
                plan_item_ids: vec![plan_item_id],
                document_count,
            }),
        }
    }
    Ok(requests)
}

struct StoredPredeterminationRow {
    id: String,
    number: String,
    plan_name: String,
    approved_cents: i64,
    patient_portion_cents: Option<i64>,
    expires_on: NaiveDate,
    plan_item_id: String,
    item_approved_cents: Option<i64>,
    item_patient_portion_cents: Option<i64>,
    coinsurance_pct: Option<i64>,
    reduction_reason: Option<String>,
    approved_fee_cents: Option<i64>,
    request_fee_cents: Option<i64>,
}

pub(crate) fn chart_predeterminations(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
    estimated_insurer_by_item: &BTreeMap<String, i64>,
) -> rusqlite::Result<Vec<ChartPredetermination>> {
    let mut statement = db.conn().prepare(
        "SELECT predetermination.id, predetermination.number, insurance_plan.name, \
                predetermination.approved_cents, predetermination.patient_portion_cents, \
                predetermination.expires_on, item.plan_item_id, item.approved_cents, \
                item.patient_portion_cents, item.coinsurance_pct, item.reduction_reason, \
                item.approved_fee_cents, \
                (SELECT req_item.fee_cents FROM predetermination_request_item req_item \
                 WHERE req_item.request_id = predetermination.request_id \
                   AND req_item.plan_item_id = item.plan_item_id) \
         FROM predetermination \
         JOIN insurance_plan ON insurance_plan.id = predetermination.insurance_plan_id \
         JOIN predetermination_item item ON item.predetermination_id = predetermination.id \
         WHERE predetermination.chart_id = ?1 \
           AND predetermination.position = ( \
                 SELECT MAX(later.position) FROM predetermination_item named \
                 JOIN predetermination later ON later.id = named.predetermination_id \
                 WHERE named.plan_item_id = item.plan_item_id) \
         ORDER BY predetermination.position DESC, item.position",
    )?;
    let rows = statement
        .query_map([chart_id], |row| {
            Ok(StoredPredeterminationRow {
                id: row.get(0)?,
                number: row.get(1)?,
                plan_name: row.get(2)?,
                approved_cents: row.get(3)?,
                patient_portion_cents: row.get(4)?,
                expires_on: row.get::<_, SqlDate>(5)?.0,
                plan_item_id: row.get(6)?,
                item_approved_cents: row.get(7)?,
                item_patient_portion_cents: row.get(8)?,
                coinsurance_pct: row.get(9)?,
                reduction_reason: row.get(10)?,
                approved_fee_cents: row.get(11)?,
                request_fee_cents: row.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut predeterminations: Vec<ChartPredetermination> = Vec::new();
    for row in rows {
        let reference_cents = estimated_insurer_by_item
            .get(&row.plan_item_id)
            .copied()
            .or(row.request_fee_cents)
            .or(row.approved_fee_cents);
        let reduced = row.reduction_reason.is_some()
            || row
                .item_approved_cents
                .zip(reference_cents)
                .is_some_and(|(approved, reference)| approved < reference);
        let item = ChartPredeterminationItem {
            plan_item_id: row.plan_item_id.clone(),
            approved_cents: row.item_approved_cents,
            patient_portion_cents: row.item_patient_portion_cents,
            coinsurance_pct: row.coinsurance_pct,
            reduction_reason: row.reduction_reason,
            reduced,
        };
        match predeterminations.last_mut() {
            Some(last) if last.id == row.id => {
                last.plan_item_ids.push(row.plan_item_id);
                last.items.push(item);
            }
            _ => predeterminations.push(ChartPredetermination {
                id: row.id,
                number: row.number,
                plan_name: row.plan_name,
                approved_cents: row.approved_cents,
                patient_portion_cents: row.patient_portion_cents,
                expires_on: row.expires_on,
                expired: row.expires_on < today,
                plan_item_ids: vec![row.plan_item_id],
                items: vec![item],
            }),
        }
    }
    Ok(predeterminations)
}

pub(crate) fn item_has_unexpired_predetermination(
    db: &Db,
    chart_id: &str,
    plan_item_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS( \
           SELECT 1 FROM predetermination_item item \
           JOIN predetermination p ON p.id = item.predetermination_id \
           WHERE p.chart_id = ?1 AND item.plan_item_id = ?2 AND p.expires_on >= ?3)",
        params![chart_id, plan_item_id, SqlDate(today)],
        |row| row.get(0),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApprovedPredeterminationTarget {
    pub predetermination_id: String,
    pub number: String,
    pub plan_item_id: String,
    pub approved_procedure_code_id: Option<String>,
    pub approved_code: Option<String>,
    pub approved_tooth: Option<String>,
    pub approved_fee_cents: Option<i64>,
    pub item_approved_cents: Option<i64>,
    pub total_approved_cents: i64,
    pub item_count: i64,
}

impl ApprovedPredeterminationTarget {
    pub(crate) fn expected_fee_cents(&self) -> Option<i64> {
        self.approved_fee_cents
            .or(self.item_approved_cents)
            .or_else(|| (self.item_count == 1).then_some(self.total_approved_cents))
    }
}

fn read_approved_target(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<ApprovedPredeterminationTarget> {
    Ok(ApprovedPredeterminationTarget {
        predetermination_id: row.get(0)?,
        number: row.get(1)?,
        plan_item_id: row.get(2)?,
        approved_procedure_code_id: row.get(3)?,
        approved_code: row.get(4)?,
        approved_tooth: row.get(5)?,
        approved_fee_cents: row.get(6)?,
        item_approved_cents: row.get(7)?,
        total_approved_cents: row.get(8)?,
        item_count: row.get(9)?,
    })
}

pub(crate) fn latest_for_plan_item(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
    insurance_plan_id: &str,
    plan_item_id: &str,
) -> rusqlite::Result<Option<ApprovedPredeterminationTarget>> {
    db.conn()
        .query_row(
            "SELECT p.id, p.number, item.plan_item_id, item.approved_procedure_code_id, \
                    code.code, item.approved_tooth, item.approved_fee_cents, \
                    item.approved_cents, p.approved_cents, \
                    (SELECT COUNT(*) FROM predetermination_item all_items \
                     WHERE all_items.predetermination_id = p.id) \
             FROM predetermination p \
             JOIN predetermination_item item ON item.predetermination_id = p.id \
             LEFT JOIN procedurecode code ON code.id = item.approved_procedure_code_id \
             WHERE p.chart_id = ?1 \
               AND (p.coverage_id = ?2 OR p.insurance_plan_id = ?3) \
               AND item.plan_item_id = ?4 \
             ORDER BY p.position DESC LIMIT 1",
            params![chart_id, coverage_id, insurance_plan_id, plan_item_id],
            read_approved_target,
        )
        .optional()
}

pub(crate) fn latest_for_code_and_tooth(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
    insurance_plan_id: &str,
    procedure_code_id: &str,
    tooth: Option<&str>,
) -> rusqlite::Result<Option<ApprovedPredeterminationTarget>> {
    db.conn()
        .query_row(
            "SELECT p.id, p.number, item.plan_item_id, item.approved_procedure_code_id, \
                    code.code, item.approved_tooth, item.approved_fee_cents, \
                    item.approved_cents, p.approved_cents, \
                    (SELECT COUNT(*) FROM predetermination_item all_items \
                     WHERE all_items.predetermination_id = p.id) \
             FROM predetermination p \
             JOIN predetermination_item item ON item.predetermination_id = p.id \
             LEFT JOIN procedurecode code ON code.id = item.approved_procedure_code_id \
             WHERE p.chart_id = ?1 \
               AND (p.coverage_id = ?2 OR p.insurance_plan_id = ?3) \
               AND item.approved_procedure_code_id = ?4 \
               AND COALESCE(item.approved_tooth, '') = COALESCE(?5, '') \
             ORDER BY p.position DESC LIMIT 1",
            params![
                chart_id,
                coverage_id,
                insurance_plan_id,
                procedure_code_id,
                tooth
            ],
            read_approved_target,
        )
        .optional()
}

pub(crate) fn targets_for_predetermination(
    db: &Db,
    predetermination_id: &str,
) -> rusqlite::Result<Vec<ApprovedPredeterminationTarget>> {
    let mut statement = db.conn().prepare(
        "SELECT p.id, p.number, item.plan_item_id, item.approved_procedure_code_id, \
                code.code, item.approved_tooth, item.approved_fee_cents, \
                item.approved_cents, p.approved_cents, \
                (SELECT COUNT(*) FROM predetermination_item all_items \
                 WHERE all_items.predetermination_id = p.id) \
         FROM predetermination p \
         JOIN predetermination_item item ON item.predetermination_id = p.id \
         LEFT JOIN procedurecode code ON code.id = item.approved_procedure_code_id \
         WHERE p.id = ?1 \
         ORDER BY item.position",
    )?;
    statement
        .query_map([predetermination_id], read_approved_target)?
        .collect()
}

pub(crate) fn predetermination_number(
    db: &Db,
    predetermination_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT number FROM predetermination WHERE id = ?1",
            [predetermination_id],
            |row| row.get(0),
        )
        .optional()
}
