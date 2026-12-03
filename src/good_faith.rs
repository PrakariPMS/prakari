use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, add_business_days};
use crate::db::Db;
use crate::fee_catalog;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};
use crate::procedure_codes;
use crate::visit_state::{AppointmentStatus, VisitAction};

const GIVE_GOOD_FAITH_ESTIMATE: &str = "give_good_faith_estimate";
const GOOD_FAITH_ESTIMATE: &str = "good_faith_estimate";
const APPOINTMENT_TABLE: &str = "appointment";
const ESTIMATE_TABLE: &str = "good_faith_estimate";
const CURRENT_PLAN_VERSION: &str = "current";
const DECLINED_ITEM: &str = "declined";
const LONG_NOTICE_BUSINESS_DAYS: u32 = 10;
const SHORT_NOTICE_BUSINESS_DAYS: u32 = 3;
const LONG_NOTICE_DELIVERY_BUSINESS_DAYS: u32 = 3;
const SHORT_NOTICE_DELIVERY_BUSINESS_DAYS: u32 = 1;
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};

#[derive(Debug)]
pub enum GoodFaithError {
    UnknownAppointment,
    NotScheduled,
    NoPlannedTreatment,
    NoFee { code: String },
    NoBirthDate,
    NoBillingIdentifiers,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for GoodFaithError {
    fn from(failure: rusqlite::Error) -> Self {
        GoodFaithError::Database(failure)
    }
}

impl From<ZoneError> for GoodFaithError {
    fn from(failure: ZoneError) -> Self {
        GoodFaithError::Zone(failure)
    }
}

impl From<GoodFaithError> for CommandError {
    fn from(failure: GoodFaithError) -> Self {
        match failure {
            GoodFaithError::Database(failure) => CommandError::Database(failure),
            GoodFaithError::Zone(failure) => CommandError::from(failure),
            other => CommandError::GoodFaith(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Visit,
    Separate,
}

impl LineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LineKind::Visit => "visit",
            LineKind::Separate => "separate",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [LineKind::Visit, LineKind::Separate]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem {
    pub kind: LineKind,
    pub plan_item_id: String,
    pub code: String,
    pub description: String,
    pub tooth: Option<String>,
    pub fee_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodFaithCopy {
    pub id: String,
    pub appointment_id: String,
    pub patient_name: String,
    pub patient_birth_date: NaiveDate,
    pub practice_name: String,
    pub billing_npi: String,
    pub tax_id: String,
    pub office_address: String,
    pub primary_service: String,
    pub scheduled_on: NaiveDate,
    pub service_on: NaiveDate,
    pub due_on: Option<NaiveDate>,
    pub provided_on: NaiveDate,
    pub total_cents: i64,
    pub items: Vec<CopyItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodFaithRead {
    pub scheduled_on: NaiveDate,
    pub service_on: NaiveDate,
    pub due_on: Option<NaiveDate>,
    pub coverage_in_force: bool,
    pub changed: bool,
    pub latest: Option<GoodFaithCopy>,
    pub can_give: bool,
}

struct VisitFacts {
    chart_id: String,
    office_id: String,
    status: String,
    service_on: NaiveDate,
    primary_service: Option<String>,
    patient_name: String,
    birth_date: Option<NaiveDate>,
    practice_name: String,
    billing_npi: Option<String>,
    tax_id: Option<String>,
    office_address: String,
}

struct Notice {
    scheduled_on: NaiveDate,
    service_on: NaiveDate,
    due_on: Option<NaiveDate>,
}

struct Line {
    plan_item_id: String,
    code: String,
    description: String,
    tooth: Option<String>,
    fee_cents: Option<i64>,
}

struct Location {
    office_id: String,
    patient_id: String,
}

pub fn give_good_faith_estimate(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<GoodFaithCopy, CommandError> {
    let location = locate(db, appointment_id)?;
    let offices = match &location {
        Some(found) => vec![found.office_id.clone()],
        None => all_office_ids(db)?,
    };
    let estimate_id = commands::run_refusable_at_offices(
        db,
        GIVE_GOOD_FAITH_ESTIMATE,
        request,
        Permission::ScheduleBook,
        &offices,
        location.as_ref().map(|found| found.patient_id.as_str()),
        |db, command_id| {
            commands::require_permission(db, request.user_id, &VIEW_PATIENT)?;
            store_copy(db, request, appointment_id, command_id)
        },
    )?;
    Ok(copy_by_id(db, &estimate_id)?)
}

pub fn good_faith_estimate(
    db: &Db,
    reader: &Reader,
    appointment_id: &str,
) -> Result<GoodFaithRead, CommandError> {
    let offices = match locate(db, appointment_id)? {
        Some(found) => vec![found.office_id],
        None => all_office_ids(db)?,
    };
    let target = ReadTarget::ChartRow {
        table: APPOINTMENT_TABLE,
        id: appointment_id,
    };
    commands::authorize_read(db, reader, GOOD_FAITH_ESTIMATE, VIEW_PATIENT, target)?;
    commands::read_at_offices(
        db,
        reader,
        GOOD_FAITH_ESTIMATE,
        Permission::ScheduleBook,
        &offices,
        target,
        |db| read_rows(db, appointment_id),
    )
}

fn locate(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<Location>> {
    db.conn()
        .query_row(
            "SELECT appointment.office_id, chart.patient_id FROM appointment \
             JOIN chart ON chart.id = appointment.chart_id WHERE appointment.id = ?1",
            [appointment_id],
            |row| {
                Ok(Location {
                    office_id: row.get(0)?,
                    patient_id: row.get(1)?,
                })
            },
        )
        .optional()
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()
}

fn read_rows(db: &Db, appointment_id: &str) -> Result<GoodFaithRead, GoodFaithError> {
    let facts = visit_facts(db, appointment_id)?.ok_or(GoodFaithError::UnknownAppointment)?;
    let today = local_time::local_today(db, &facts.office_id)?;
    let notice = notice(db, appointment_id, &facts)?;
    let lines = visit_lines(db, appointment_id, &facts, today)?;
    let latest = latest_copy(db, appointment_id)?;
    let scheduled = facts.status == AppointmentStatus::Scheduled.as_str();
    Ok(GoodFaithRead {
        scheduled_on: notice.scheduled_on,
        service_on: notice.service_on,
        due_on: notice.due_on,
        coverage_in_force: coverage_in_force(db, &facts.chart_id, today)?,
        changed: latest.as_ref().is_some_and(|copy| changed(copy, &lines)),
        latest,
        can_give: scheduled && !lines.is_empty(),
    })
}

fn store_copy(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    command_id: &str,
) -> Result<String, CommandError> {
    let facts = visit_facts(db, appointment_id)?.ok_or(GoodFaithError::UnknownAppointment)?;
    if facts.status != AppointmentStatus::Scheduled.as_str() {
        return Err(GoodFaithError::NotScheduled.into());
    }
    let today = local_time::local_today(db, &facts.office_id).map_err(GoodFaithError::from)?;
    let lines = visit_lines(db, appointment_id, &facts, today)?;
    if lines.is_empty() {
        return Err(GoodFaithError::NoPlannedTreatment.into());
    }
    let total_cents = priced_total(&lines)?;
    let birth_date = facts.birth_date.ok_or(GoodFaithError::NoBirthDate)?;
    let (Some(billing_npi), Some(tax_id)) = (&facts.billing_npi, &facts.tax_id) else {
        return Err(GoodFaithError::NoBillingIdentifiers.into());
    };
    let notice = notice(db, appointment_id, &facts)?;
    let on_visit: BTreeSet<String> = lines.iter().map(|line| line.plan_item_id.clone()).collect();
    let separate = separate_lines(db, &facts, today, &on_visit)?;
    let estimate_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO good_faith_estimate \
         (id, position, appointment_id, chart_id, office_id, patient_name, patient_birth_date, \
          practice_name, billing_npi, tax_id, office_address, primary_service, scheduled_on, \
          service_on, due_on, provided_on, total_cents, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM good_faith_estimate), ?2, ?3, ?4, \
                 ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            estimate_id,
            appointment_id,
            facts.chart_id,
            facts.office_id,
            facts.patient_name,
            SqlDate(birth_date),
            facts.practice_name,
            billing_npi,
            tax_id,
            facts.office_address,
            primary_service(&facts, &lines),
            SqlDate(notice.scheduled_on),
            SqlDate(notice.service_on),
            notice.due_on.map(SqlDate),
            SqlDate(today),
            total_cents,
            command_id,
        ],
    )?;
    store_items(db, &estimate_id, &lines, &separate)?;
    let patient_id = locate(db, appointment_id)?.map(|found| found.patient_id);
    commands::audit_success(
        db,
        request,
        GIVE_GOOD_FAITH_ESTIMATE,
        ESTIMATE_TABLE,
        &estimate_id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(estimate_id)
}

fn primary_service(facts: &VisitFacts, lines: &[Line]) -> String {
    facts
        .primary_service
        .clone()
        .or_else(|| lines.first().map(|line| line.description.clone()))
        .unwrap_or_default()
}

fn priced_total(lines: &[Line]) -> Result<i64, GoodFaithError> {
    lines
        .iter()
        .try_fold(0, |total, line| match line.fee_cents {
            Some(fee_cents) => Ok(total + fee_cents),
            None => Err(GoodFaithError::NoFee {
                code: line.code.clone(),
            }),
        })
}

fn store_items(
    db: &Db,
    estimate_id: &str,
    visit: &[Line],
    separate: &[Line],
) -> rusqlite::Result<()> {
    let tagged = visit
        .iter()
        .map(|line| (LineKind::Visit, line))
        .chain(separate.iter().map(|line| (LineKind::Separate, line)));
    for (position, (kind, line)) in (1_i64..).zip(tagged) {
        db.conn().execute(
            "INSERT INTO good_faith_estimate_item \
             (estimate_id, position, kind, plan_item_id, code, description, tooth, fee_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                estimate_id,
                position,
                kind.as_str(),
                line.plan_item_id,
                line.code,
                line.description,
                line.tooth,
                line.fee_cents,
            ],
        )?;
    }
    Ok(())
}

fn visit_facts(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<VisitFacts>> {
    db.conn()
        .query_row(
            "SELECT appointment.chart_id, appointment.office_id, appointment.status, \
                    substr(appointment.starts_local, 1, 10), appointment_type.name, \
                    person.first_name || ' ' || person.last_name, person.birth_date, \
                    practice.name, COALESCE(office.billing_npi, practice.billing_npi), \
                    COALESCE(office.tax_id, practice.tax_id), \
                    building.street || ', ' || building.city || ', ' || building.region \
                      || ' ' || building.postal_code \
             FROM appointment \
             JOIN chart ON chart.id = appointment.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             JOIN office ON office.id = appointment.office_id \
             JOIN practice ON practice.id = office.practice_id \
             JOIN building ON building.id = office.building_id \
             LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
             WHERE appointment.id = ?1",
            [appointment_id],
            |row| {
                Ok(VisitFacts {
                    chart_id: row.get(0)?,
                    office_id: row.get(1)?,
                    status: row.get(2)?,
                    service_on: row.get::<_, SqlDate>(3)?.0,
                    primary_service: row.get(4)?,
                    patient_name: row.get(5)?,
                    birth_date: row.get::<_, Option<SqlDate>>(6)?.map(|date| date.0),
                    practice_name: row.get(7)?,
                    billing_npi: row.get(8)?,
                    tax_id: row.get(9)?,
                    office_address: row.get(10)?,
                })
            },
        )
        .optional()
}

fn notice(db: &Db, appointment_id: &str, facts: &VisitFacts) -> Result<Notice, GoodFaithError> {
    let scheduled_at: SqlInstant = db.conn().query_row(
        "SELECT event.occurred_at FROM appointment_event event \
         WHERE event.appointment_id = ?1 AND event.type IN (?2, ?3) \
           AND NOT EXISTS (SELECT 1 FROM appointment_event undo WHERE undo.undoes_event_id = event.id) \
         ORDER BY event.position DESC LIMIT 1",
        params![
            appointment_id,
            VisitAction::Book.stored_event(),
            VisitAction::Reschedule.stored_event()
        ],
        |row| row.get(0),
    )?;
    let scheduled_on =
        local_time::local_date_at(db, &facts.office_id, scheduled_at.0)?.min(facts.service_on);
    Ok(Notice {
        scheduled_on,
        service_on: facts.service_on,
        due_on: due_on(scheduled_on, facts.service_on, &holidays(db)?),
    })
}

fn due_on(
    scheduled_on: NaiveDate,
    service_on: NaiveDate,
    holidays: &BTreeSet<NaiveDate>,
) -> Option<NaiveDate> {
    let after = |days| add_business_days(scheduled_on, days, holidays);
    if after(LONG_NOTICE_BUSINESS_DAYS) <= service_on {
        Some(after(LONG_NOTICE_DELIVERY_BUSINESS_DAYS))
    } else if after(SHORT_NOTICE_BUSINESS_DAYS) <= service_on {
        Some(after(SHORT_NOTICE_DELIVERY_BUSINESS_DAYS))
    } else {
        None
    }
}

fn holidays(db: &Db) -> rusqlite::Result<BTreeSet<NaiveDate>> {
    let mut statement = db.conn().prepare("SELECT on_date FROM holiday")?;
    statement
        .query_map([], |row| Ok(row.get::<_, SqlDate>(0)?.0))?
        .collect()
}

struct PlanItemRef {
    id: String,
    procedure_code_id: String,
    code: String,
}

fn visit_lines(
    db: &Db,
    appointment_id: &str,
    facts: &VisitFacts,
    today: NaiveDate,
) -> Result<Vec<Line>, GoodFaithError> {
    chart_events::plan::appointment_item_rows(db, &[appointment_id.to_string()])?
        .into_iter()
        .filter_map(|row| {
            row.plan_item_id.map(|id| PlanItemRef {
                id,
                procedure_code_id: row.procedure_code_id,
                code: row.code,
            })
        })
        .map(|item| priced_line(db, facts, today, &item))
        .collect()
}

fn separate_lines(
    db: &Db,
    facts: &VisitFacts,
    today: NaiveDate,
    on_visit: &BTreeSet<String>,
) -> Result<Vec<Line>, GoodFaithError> {
    let Some(version_id) =
        chart_events::plan::latest_current_version_id(db, &facts.chart_id, CURRENT_PLAN_VERSION)?
    else {
        return Ok(Vec::new());
    };
    chart_events::plan::version_items(db, &version_id)?
        .into_iter()
        .filter(|listed| {
            listed.status != DECLINED_ITEM && !listed.completed && !on_visit.contains(&listed.id)
        })
        .map(|listed| {
            let code = code_of(db, &listed.procedure_code_id)?;
            line(
                db,
                today,
                &PlanItemRef {
                    id: listed.id,
                    procedure_code_id: listed.procedure_code_id,
                    code,
                },
            )
        })
        .collect()
}

fn code_of(db: &Db, procedure_code_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT code FROM procedurecode WHERE id = ?1",
        [procedure_code_id],
        |row| row.get(0),
    )
}

fn line(db: &Db, today: NaiveDate, item: &PlanItemRef) -> Result<Line, GoodFaithError> {
    let tooth = chart_events::plan::item_targets(db, &item.id)?
        .into_iter()
        .next()
        .and_then(|target| target.tooth.or(target.region));
    Ok(Line {
        plan_item_id: item.id.clone(),
        code: item.code.clone(),
        description: procedure_codes::description_on(db, &item.procedure_code_id, today)?,
        tooth,
        fee_cents: None,
    })
}

fn priced_line(
    db: &Db,
    facts: &VisitFacts,
    today: NaiveDate,
    item: &PlanItemRef,
) -> Result<Line, GoodFaithError> {
    let recorded_at = chart_events::plan::item_recorded_at(db, &item.id)?;
    let item_date = local_time::local_date_at(db, &facts.office_id, recorded_at.0)?;
    Ok(Line {
        fee_cents: fee_catalog::plan_item_fee_cents(
            db,
            &facts.chart_id,
            &item.procedure_code_id,
            &facts.office_id,
            today,
            item_date,
        )?,
        ..line(db, today, item)?
    })
}

fn coverage_in_force(db: &Db, chart_id: &str, today: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM coverage WHERE chart_id = ?1 AND effective_from <= ?2 \
           AND (effective_to IS NULL OR ?2 < effective_to))",
        params![chart_id, SqlDate(today)],
        |row| row.get(0),
    )
}

fn changed(copy: &GoodFaithCopy, lines: &[Line]) -> bool {
    let mut given: Vec<(&str, Option<i64>)> = copy
        .items
        .iter()
        .filter(|item| item.kind == LineKind::Visit)
        .map(|item| (item.plan_item_id.as_str(), item.fee_cents))
        .collect();
    let mut current: Vec<(&str, Option<i64>)> = lines
        .iter()
        .map(|line| (line.plan_item_id.as_str(), line.fee_cents))
        .collect();
    given.sort();
    current.sort();
    given != current
}

fn latest_copy(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<GoodFaithCopy>> {
    let latest: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM good_faith_estimate WHERE appointment_id = ?1 \
             ORDER BY position DESC LIMIT 1",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()?;
    latest.map(|id| copy_by_id(db, &id)).transpose()
}

fn copy_by_id(db: &Db, estimate_id: &str) -> rusqlite::Result<GoodFaithCopy> {
    let copy = db.conn().query_row(
        "SELECT id, appointment_id, patient_name, patient_birth_date, practice_name, billing_npi, \
                tax_id, office_address, primary_service, scheduled_on, service_on, due_on, \
                provided_on, total_cents \
         FROM good_faith_estimate WHERE id = ?1",
        [estimate_id],
        |row| {
            Ok(GoodFaithCopy {
                id: row.get(0)?,
                appointment_id: row.get(1)?,
                patient_name: row.get(2)?,
                patient_birth_date: row.get::<_, SqlDate>(3)?.0,
                practice_name: row.get(4)?,
                billing_npi: row.get(5)?,
                tax_id: row.get(6)?,
                office_address: row.get(7)?,
                primary_service: row.get(8)?,
                scheduled_on: row.get::<_, SqlDate>(9)?.0,
                service_on: row.get::<_, SqlDate>(10)?.0,
                due_on: row.get::<_, Option<SqlDate>>(11)?.map(|date| date.0),
                provided_on: row.get::<_, SqlDate>(12)?.0,
                total_cents: row.get(13)?,
                items: Vec::new(),
            })
        },
    )?;
    Ok(GoodFaithCopy {
        items: copy_items(db, estimate_id)?,
        ..copy
    })
}

fn copy_items(db: &Db, estimate_id: &str) -> rusqlite::Result<Vec<CopyItem>> {
    let mut statement = db.conn().prepare(
        "SELECT kind, plan_item_id, code, description, tooth, fee_cents \
         FROM good_faith_estimate_item WHERE estimate_id = ?1 ORDER BY position",
    )?;
    statement
        .query_map([estimate_id], |row| {
            let kind: String = row.get(0)?;
            Ok(CopyItem {
                kind: LineKind::parse(&kind).ok_or(rusqlite::Error::InvalidQuery)?,
                plan_item_id: row.get(1)?,
                code: row.get(2)?,
                description: row.get(3)?,
                tooth: row.get(4)?,
                fee_cents: row.get(5)?,
            })
        })?
        .collect()
}
