use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Months, NaiveDate, NaiveDateTime};
use prakari_rules::patient_record_lifecycle::ACTIVE_RECORD_STATE;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::claims::{CLOSED_EVENT, SUBMITTED_EVENT};
use crate::clinical::ProcedureState;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::{self, CommandError, PatientSight, ReadTarget, Reader};
use crate::dates::{self, SqlDate};
use crate::db::Db;
use crate::local_time::{self, ZoneError};
use crate::outreach::{self, LastContact};
use crate::permissions::{self, Access, Permission};
pub use crate::recall_types::{RecallDueByType, recall_due_by_type};
use crate::receipts;
use crate::schedule::AppointmentStatus;

const DUE_RECALL: &str = "due_recall";
const DUE_RECALL_UNBOOKED: &str = "due_recall_unbooked";
const SHORT_NOTICE: &str = "short_notice";
const UNALLOCATED_PAYMENTS: &str = "unallocated_payments";
const OPEN_CLAIMS: &str = "open_claims";
const LAB_CASES_BY_DELIVERY_DATE: &str = "lab_cases_by_delivery_date";
const VIEW_SCHEDULE: Access = Access {
    permission: Permission::ScheduleView,
    office_id: None,
};
const VIEW_LEDGER: Access = Access {
    permission: Permission::MoneyViewLedger,
    office_id: None,
};
const VIEW_CLAIMS: Access = Access {
    permission: Permission::ClaimView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecallKind {
    Prophy,
    PerioMaintenance,
}

impl RecallKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RecallKind::Prophy => "prophy",
            RecallKind::PerioMaintenance => "perio_maintenance",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RecallKind::Prophy => "Prophy",
            RecallKind::PerioMaintenance => "Periodontal maintenance",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "prophy" => Some(RecallKind::Prophy),
            "perio_maintenance" => Some(RecallKind::PerioMaintenance),
            _ => None,
        }
    }
}

impl ToSql for RecallKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for RecallKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRecall {
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub last_trigger_date: NaiveDate,
    pub due_date: NaiveDate,
    pub months_overdue: u32,
    pub interval_months: u32,
    pub recall_kind: RecallKind,
    pub counted_from: NaiveDate,
    pub next_visit: Option<NextVisit>,
    pub next_visit_withheld: bool,
    pub bookable: bool,
    pub last_contact: Option<LastContact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortNoticeItem {
    pub plan_item_id: Option<String>,
    pub procedure_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortNotice {
    pub appointment_id: String,
    pub chart_id: String,
    pub office_id: String,
    pub starts_local: String,
    pub items: Vec<ShortNoticeItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnallocatedPayment {
    pub receipt_id: String,
    pub office_id: String,
    pub amount_cents: i64,
    pub unallocated_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenClaim {
    pub claim_id: String,
    pub chart_id: String,
    pub carrier_id: String,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabCaseDelivery {
    pub lab_case_id: String,
    pub chart_id: String,
    pub appointment_id: Option<String>,
    pub delivery_starts_local: Option<String>,
    pub appointment_status: Option<String>,
    pub due_on: NaiveDate,
    pub stage: String,
}

#[derive(Debug)]
pub enum ListError {
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<ZoneError> for ListError {
    fn from(failure: ZoneError) -> Self {
        ListError::Zone(failure)
    }
}

impl From<rusqlite::Error> for ListError {
    fn from(failure: rusqlite::Error) -> Self {
        ListError::Database(failure)
    }
}

impl From<ListError> for CommandError {
    fn from(failure: ListError) -> Self {
        match failure {
            ListError::Zone(failure) => failure.into(),
            ListError::Database(failure) => CommandError::Database(failure),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextVisit {
    pub appointment_id: String,
    pub office_id: String,
    pub date: NaiveDate,
    pub starts_local: NaiveDateTime,
}

pub(crate) struct ScheduleSight {
    offices: BTreeSet<String>,
    every_office: bool,
}

impl ScheduleSight {
    pub(crate) fn of(db: &Db, user_id: &str) -> rusqlite::Result<ScheduleSight> {
        let offices = permissions::offices_permitting(db, user_id, Permission::ScheduleView)?;
        Self::from_offices(db, offices)
    }

    pub(crate) fn for_patient(db: &Db, sight: &PatientSight) -> rusqlite::Result<ScheduleSight> {
        let offices = sight.offices(db, Permission::ScheduleView)?;
        Self::from_offices(db, offices)
    }

    fn from_offices(db: &Db, offices: BTreeSet<String>) -> rusqlite::Result<ScheduleSight> {
        let all_offices: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM office", [], |row| row.get(0))?;
        let every_office = offices.len() as i64 == all_offices;
        Ok(ScheduleSight {
            offices,
            every_office,
        })
    }

    pub(crate) fn offices(&self) -> &BTreeSet<String> {
        &self.offices
    }

    pub(crate) fn withholds_absent(&self) -> bool {
        !self.every_office
    }

    pub(crate) fn filter(&self, visit: Option<NextVisit>) -> (Option<NextVisit>, bool) {
        match visit {
            Some(visit) if self.offices.contains(&visit.office_id) => (Some(visit), false),
            Some(_) => (None, true),
            None => (None, self.withholds_absent()),
        }
    }

    pub(crate) fn filter_at<T>(&self, office_id: &str, value: T) -> (Option<T>, bool) {
        if self.offices.contains(office_id) {
            (Some(value), false)
        } else {
            (None, true)
        }
    }
}

struct ChartVisit {
    appointment_id: String,
    office_id: String,
    starts_local: String,
    starts_utc: NaiveDateTime,
    status: String,
}

struct Candidate {
    chart_id: String,
    patient_id: String,
    patient_name: String,
    home_office_id: String,
    interval_months: Option<u32>,
    last_trigger_date: NaiveDate,
    recall_from: Option<NaiveDate>,
    recall_kind: RecallKind,
    outreach_stopped: bool,
    deceased: bool,
}

impl Candidate {
    fn counted_from(&self) -> NaiveDate {
        match self.recall_from {
            Some(restarted) if restarted > self.last_trigger_date => restarted,
            _ => self.last_trigger_date,
        }
    }

    fn due(&self) -> Option<(NaiveDate, u32)> {
        let months = self.interval_months?;
        let due_date = self
            .counted_from()
            .checked_add_months(Months::new(months))?;
        Some((due_date, months))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartRecall {
    pub last_trigger_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
}

pub fn due_recall(db: &Db, reader: &Reader) -> Result<Vec<DueRecall>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        DUE_RECALL,
        VIEW_SCHEDULE,
        ReadTarget::Query,
        due_rows,
    )
}

pub(crate) fn due_rows(db: &Db, held: &BTreeSet<String>) -> Result<Vec<DueRecall>, ListError> {
    let now = db.now_utc();
    let mut today_by_office: BTreeMap<String, NaiveDate> = BTreeMap::new();
    let mut due = Vec::new();
    for candidate in all_candidates(db)?.into_iter().filter(|candidate| {
        held.contains(&candidate.home_office_id)
            && !candidate.outreach_stopped
            && !candidate.deceased
    }) {
        let today = match today_by_office.get(&candidate.home_office_id) {
            Some(day) => *day,
            None => {
                let day = local_time::local_date_at(db, &candidate.home_office_id, now)?;
                *today_by_office
                    .entry(candidate.home_office_id.clone())
                    .or_insert(day)
            }
        };
        if let Some((due_date, interval_months)) =
            candidate.due().filter(|(due_date, _)| *due_date <= today)
        {
            let visits = chart_visits(db, &candidate.chart_id)?;
            let bookable = !visits.iter().any(|visit| {
                visit.status == AppointmentStatus::Scheduled.as_str() && visit.starts_utc > now
            });
            let next_visit = next_visit_from(visits, now)?;
            let (next_visit, next_visit_withheld) = recall_next_visit(next_visit, held);
            let counted_from = candidate.counted_from();
            let last_contact = outreach::last_contact(db, &candidate.patient_id, counted_from)?;
            due.push(DueRecall {
                chart_id: candidate.chart_id,
                patient_id: candidate.patient_id,
                patient_name: candidate.patient_name,
                last_trigger_date: candidate.last_trigger_date,
                due_date,
                months_overdue: months_overdue(due_date, today),
                interval_months,
                recall_kind: candidate.recall_kind,
                counted_from,
                next_visit,
                next_visit_withheld,
                bookable,
                last_contact,
            });
        }
    }
    due.sort_by(|a, b| (a.due_date, &a.chart_id).cmp(&(b.due_date, &b.chart_id)));
    Ok(due)
}

fn recall_next_visit(
    visit: Option<NextVisit>,
    held: &BTreeSet<String>,
) -> (Option<NextVisit>, bool) {
    match visit {
        Some(visit) if held.contains(&visit.office_id) => (Some(visit), false),
        Some(_) => (None, true),
        None => (None, false),
    }
}

pub(crate) fn chart_recall(db: &Db, chart_id: &str) -> rusqlite::Result<Option<ChartRecall>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(patient.recall_interval_months, recall_setting.interval_months), \
                MAX(procedure.service_date), patient.recall_from \
         FROM chart office_chart \
         JOIN patient ON patient.id = office_chart.patient_id \
         LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
         JOIN chart src_chart ON src_chart.patient_id = patient.id \
                             AND src_chart.role IN ('office', 'merged') \
                             AND src_chart.record_state = ?2 \
         JOIN procedure ON procedure.chart_id = src_chart.id \
         WHERE office_chart.id = ?1 \
           AND office_chart.role = 'office' \
           AND office_chart.record_state = ?2 \
           AND patient.record_state = ?2 \
           AND procedure.status = ?3 \
           AND EXISTS ( \
               SELECT 1 FROM recall_trigger_code rtc \
               JOIN procedurecode pc ON pc.id = rtc.procedure_code_id \
               WHERE rtc.procedure_code_id = procedure.procedure_code_id \
                 AND pc.practice_id = patient.practice_id \
           ) \
         GROUP BY office_chart.id",
    )?;
    let row = statement
        .query_row(
            params![chart_id, ACTIVE_RECORD_STATE, COMPLETED_STATUS],
            |row| {
                Ok((
                    row.get::<_, Option<u32>>(0)?,
                    row.get::<_, SqlDate>(1)?.0,
                    row.get::<_, Option<SqlDate>>(2)?.map(|date| date.0),
                ))
            },
        )
        .optional()?;
    Ok(
        row.map(|(interval_months, last_trigger_date, recall_from)| {
            let counted_from = match recall_from {
                Some(restarted) if restarted > last_trigger_date => restarted,
                _ => last_trigger_date,
            };
            let due_date = interval_months
                .and_then(|months| counted_from.checked_add_months(Months::new(months)));
            ChartRecall {
                last_trigger_date,
                due_date,
            }
        }),
    )
}

pub fn due_recall_unbooked(db: &Db, reader: &Reader) -> Result<Vec<DueRecall>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        DUE_RECALL_UNBOOKED,
        VIEW_SCHEDULE,
        ReadTarget::Query,
        unbooked_due_rows,
    )
}

fn unbooked_due_rows(db: &Db, held: &BTreeSet<String>) -> Result<Vec<DueRecall>, ListError> {
    Ok(due_rows(db, held)?
        .into_iter()
        .filter(|row| row.bookable)
        .collect())
}

fn months_overdue(due_date: NaiveDate, today: NaiveDate) -> u32 {
    let mut months = 0;
    while due_date
        .checked_add_months(Months::new(months + 1))
        .is_some_and(|reached| reached <= today)
    {
        months += 1;
    }
    months
}

pub fn short_notice(db: &Db, reader: &Reader) -> Result<Vec<ShortNotice>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        SHORT_NOTICE,
        VIEW_SCHEDULE,
        ReadTarget::Query,
        short_notice_rows,
    )
}

fn short_notice_rows(db: &Db, held: &BTreeSet<String>) -> rusqlite::Result<Vec<ShortNotice>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT appointment.id, appointment.chart_id, appointment.office_id, appointment.starts_local \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.asap = 1 AND appointment.status = ?1 \
           AND person.deceased_on IS NULL \
         ORDER BY appointment.starts_local, appointment.id",
    )?;
    let appointments = statement
        .query_map([AppointmentStatus::Scheduled.as_str()], |row| {
            Ok(ShortNotice {
                appointment_id: row.get(0)?,
                chart_id: row.get(1)?,
                office_id: row.get(2)?,
                starts_local: row.get(3)?,
                items: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    appointments
        .into_iter()
        .filter(|appointment| held.contains(&appointment.office_id))
        .map(|appointment| {
            Ok(ShortNotice {
                items: appointment_items(db, &appointment.appointment_id)?,
                ..appointment
            })
        })
        .collect()
}

pub fn unallocated_payments(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<UnallocatedPayment>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        UNALLOCATED_PAYMENTS,
        VIEW_LEDGER,
        ReadTarget::Query,
        unallocated_rows,
    )
}

fn unallocated_rows(db: &Db, held: &BTreeSet<String>) -> rusqlite::Result<Vec<UnallocatedPayment>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT receipt.id, receipt.office_id, receipt.amount_cents, \
                receipt.amount_cents - COALESCE(SUM(allocation.amount_cents), 0) \
                    - (SELECT COALESCE(SUM(refund.amount_cents), 0) FROM refund \
                       WHERE refund.receipt_id = receipt.id) \
         FROM receipt LEFT JOIN allocation ON allocation.receipt_id = receipt.id \
                                          AND allocation.reversed_by_command_id IS NULL \
         GROUP BY receipt.id \
         HAVING receipt.amount_cents > COALESCE(SUM(allocation.amount_cents), 0) \
                    + (SELECT COALESCE(SUM(refund.amount_cents), 0) FROM refund \
                       WHERE refund.receipt_id = receipt.id) \
         ORDER BY receipt.received_at, receipt.id",
    )?;
    let payments = statement
        .query_map([], |row| {
            Ok(UnallocatedPayment {
                receipt_id: row.get(0)?,
                office_id: row.get(1)?,
                amount_cents: row.get(2)?,
                unallocated_cents: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut standing = Vec::new();
    for payment in payments {
        if held.contains(&payment.office_id)
            && receipts::receipt_state(db, &payment.receipt_id)?.accepts_money_commands()
        {
            standing.push(payment);
        }
    }
    Ok(standing)
}

pub fn open_claims(db: &Db, reader: &Reader) -> Result<Vec<OpenClaim>, CommandError> {
    commands::read(
        db,
        reader,
        OPEN_CLAIMS,
        VIEW_CLAIMS,
        ReadTarget::Query,
        open_claim_rows,
    )
}

fn open_claim_rows(db: &Db) -> rusqlite::Result<Vec<OpenClaim>> {
    let claims = chart_events::unclosed_submitted_claims(db, SUBMITTED_EVENT, CLOSED_EVENT)?;
    Ok(claims
        .into_iter()
        .map(|claim| OpenClaim {
            claim_id: claim.claim_id,
            chart_id: claim.chart_id,
            carrier_id: claim.carrier_id,
            submitted_at: claim.submitted_at,
        })
        .collect())
}

pub fn lab_cases_by_delivery_date(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<LabCaseDelivery>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        LAB_CASES_BY_DELIVERY_DATE,
        VIEW_SCHEDULE,
        ReadTarget::Query,
        lab_case_rows,
    )
}

fn lab_case_rows(db: &Db, held: &BTreeSet<String>) -> rusqlite::Result<Vec<LabCaseDelivery>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT lab_case.id, lab_case.chart_id, lab_case.appointment_id, \
                appointment.starts_local, appointment.status, \
                COALESCE(appointment.office_id, patient.home_office_id), \
                lab_case.due_on, lab_case.stage \
         FROM lab_case \
         JOIN chart ON chart.id = lab_case.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         LEFT JOIN appointment ON appointment.id = lab_case.appointment_id \
         ORDER BY COALESCE(appointment.starts_local, lab_case.due_on), lab_case.id",
    )?;
    let deliveries = statement
        .query_map([], |row| {
            let office_id: String = row.get(5)?;
            Ok((
                office_id,
                LabCaseDelivery {
                    lab_case_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    appointment_id: row.get(2)?,
                    delivery_starts_local: row.get(3)?,
                    appointment_status: row.get(4)?,
                    due_on: row.get::<_, SqlDate>(6)?.0,
                    stage: row.get(7)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(deliveries
        .into_iter()
        .filter(|(office_id, _)| held.contains(office_id))
        .map(|(_, delivery)| delivery)
        .collect())
}

fn appointment_items(db: &Db, appointment_id: &str) -> rusqlite::Result<Vec<ShortNoticeItem>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT item.plan_item_id, item.procedure_id FROM appointment_item item \
         LEFT JOIN procedure ON procedure.id = item.procedure_id \
         WHERE item.appointment_id = ?1 \
           AND COALESCE(procedure.status, '') NOT IN ({voided}) \
         ORDER BY item.position",
        voided = ProcedureState::sql_voided(),
    ))?;
    statement
        .query_map([appointment_id], |row| {
            Ok(ShortNoticeItem {
                plan_item_id: row.get(0)?,
                procedure_id: row.get(1)?,
            })
        })?
        .collect()
}

fn all_candidates(db: &Db) -> rusqlite::Result<Vec<Candidate>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT office_chart.id, patient.id, person.first_name || ' ' || person.last_name, \
                patient.home_office_id, \
                COALESCE(patient.recall_interval_months, recall_setting.interval_months), \
                MAX(procedure.service_date), patient.recall_from, patient.recall_kind, \
                patient.outreach_stop IS NOT NULL, person.deceased_on IS NOT NULL \
         FROM chart office_chart \
         JOIN patient ON patient.id = office_chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
         JOIN procedurecode ON procedurecode.practice_id = patient.practice_id \
         JOIN recall_trigger_code ON recall_trigger_code.procedure_code_id = procedurecode.id \
         JOIN chart src_chart ON src_chart.patient_id = patient.id \
                             AND src_chart.role IN ('office', 'merged') \
                             AND src_chart.record_state = ?2 \
         JOIN procedure ON procedure.chart_id = src_chart.id \
                       AND procedure.procedure_code_id = procedurecode.id \
         WHERE office_chart.role = 'office' \
           AND office_chart.record_state = ?2 \
           AND patient.record_state = ?2 \
           AND procedure.status = ?1 \
         GROUP BY office_chart.id",
    )?;
    statement
        .query_map(params![COMPLETED_STATUS, ACTIVE_RECORD_STATE], |row| {
            Ok(Candidate {
                chart_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient_name: row.get(2)?,
                home_office_id: row.get(3)?,
                interval_months: row.get(4)?,
                last_trigger_date: row.get::<_, SqlDate>(5)?.0,
                recall_from: row.get::<_, Option<SqlDate>>(6)?.map(|date| date.0),
                recall_kind: row.get(7)?,
                outreach_stopped: row.get(8)?,
                deceased: row.get(9)?,
            })
        })?
        .collect()
}

pub(crate) fn has_future_appointment(
    db: &Db,
    chart_id: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<bool> {
    Ok(earliest_visit(chart_visits(db, chart_id)?, |visit| {
        visit.status == AppointmentStatus::Scheduled.as_str() && visit.starts_utc > now
    })
    .is_some())
}

pub(crate) fn next_visit(db: &Db, patient_id: &str) -> rusqlite::Result<Option<NextVisit>> {
    let Some(chart_id) = office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    next_chart_visit(db, &chart_id, db.now_utc())
}

pub(crate) fn next_visit_for_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<NextVisit>> {
    next_chart_visit(db, chart_id, db.now_utc())
}

pub(crate) fn upcoming_chart_visits(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<NextVisit>> {
    let now = db.now_utc();
    let mut visits: Vec<ChartVisit> = chart_visits(db, chart_id)?
        .into_iter()
        .filter(|visit| open_visit(&visit.status) && visit.starts_utc >= now)
        .collect();
    visits.sort_by(|left, right| {
        (left.starts_utc, &left.appointment_id).cmp(&(right.starts_utc, &right.appointment_id))
    });
    visits
        .into_iter()
        .map(|visit| {
            let starts_local = wall_time(&visit.starts_local)?;
            Ok(NextVisit {
                appointment_id: visit.appointment_id,
                office_id: visit.office_id,
                date: starts_local.date(),
                starts_local,
            })
        })
        .collect()
}

fn next_chart_visit(
    db: &Db,
    chart_id: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<Option<NextVisit>> {
    next_visit_from(chart_visits(db, chart_id)?, now)
}

fn next_visit_from(
    visits: Vec<ChartVisit>,
    now: NaiveDateTime,
) -> rusqlite::Result<Option<NextVisit>> {
    let Some(visit) = earliest_visit(visits, |visit| {
        open_visit(&visit.status) && visit.starts_utc >= now
    }) else {
        return Ok(None);
    };
    let starts_local = wall_time(&visit.starts_local)?;
    Ok(Some(NextVisit {
        appointment_id: visit.appointment_id,
        office_id: visit.office_id,
        date: starts_local.date(),
        starts_local,
    }))
}

fn open_visit(status: &str) -> bool {
    status != AppointmentStatus::Cancelled.as_str() && status != AppointmentStatus::NoShow.as_str()
}

pub(crate) fn office_chart_id(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT id FROM chart \
         WHERE patient_id = ?1 AND role = 'office' AND record_state = ?2",
    )?;
    statement
        .query_row(params![patient_id, ACTIVE_RECORD_STATE], |row| row.get(0))
        .optional()
}

fn chart_visits(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<ChartVisit>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT id, office_id, starts_local, starts_local || start_utc_offset, status \
         FROM appointment WHERE chart_id IN ({charts})"
    ))?;
    statement
        .query_map([chart_id], |row| {
            Ok(ChartVisit {
                appointment_id: row.get(0)?,
                office_id: row.get(1)?,
                starts_local: row.get(2)?,
                starts_utc: utc_start(&row.get::<_, String>(3)?)?,
                status: row.get(4)?,
            })
        })?
        .collect()
}

fn earliest_visit(
    visits: Vec<ChartVisit>,
    keep: impl Fn(&ChartVisit) -> bool,
) -> Option<ChartVisit> {
    let mut kept: Vec<ChartVisit> = visits.into_iter().filter(keep).collect();
    kept.sort_by(|left, right| {
        (&left.starts_utc, &left.appointment_id).cmp(&(&right.starts_utc, &right.appointment_id))
    });
    kept.into_iter().next()
}

fn utc_start(text: &str) -> rusqlite::Result<NaiveDateTime> {
    DateTime::parse_from_rfc3339(text)
        .map(|instant| instant.naive_utc())
        .map_err(|failure| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(failure),
            )
        })
}

fn wall_time(text: &str) -> rusqlite::Result<NaiveDateTime> {
    dates::parse_local_datetime(text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(UnreadableLocalTime(text.to_string())),
        )
    })
}

#[derive(Debug)]
struct UnreadableLocalTime(String);

impl std::fmt::Display for UnreadableLocalTime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UnreadableLocalTime {}
