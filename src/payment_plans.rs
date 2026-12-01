use chrono::{Months, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::permissions::Permission;
use crate::receipts;

const SET_UP_PAYMENT_PLAN: &str = "set_up_payment_plan";
const END_PAYMENT_PLAN: &str = "end_payment_plan";
const PAYMENT_PLAN_TABLE: &str = "payment_plan";
const MAX_MONTHLY_COUNT: u32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPaymentPlan<'a> {
    pub patient_id: &'a str,
    pub total_cents: i64,
    pub down_cents: i64,
    pub monthly_cents: i64,
    pub monthly_count: u32,
    pub first_monthly_on: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallmentKind {
    Down,
    Monthly,
}

impl InstallmentKind {
    fn as_str(self) -> &'static str {
        match self {
            InstallmentKind::Down => "down",
            InstallmentKind::Monthly => "monthly",
        }
    }

    fn from_sql_str(value: &str) -> rusqlite::Result<Self> {
        match value {
            "down" => Ok(InstallmentKind::Down),
            "monthly" => Ok(InstallmentKind::Monthly),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown installment kind: {other}").into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallmentStanding {
    Paid,
    Due,
    Missed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installment {
    pub position: i64,
    pub kind: InstallmentKind,
    pub due_on: NaiveDate,
    pub amount_cents: i64,
    pub paid_cents: i64,
    pub standing: InstallmentStanding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentPlan {
    pub id: String,
    pub patient_id: String,
    pub total_cents: i64,
    pub paid_cents: i64,
    pub balance_cents: i64,
    pub started_on: NaiveDate,
    pub installments: Vec<Installment>,
    pub allowed_actions: Vec<PlanAction>,
}

#[derive(Debug)]
pub enum PaymentPlanError {
    UnknownPatient,
    AmountNotPositive,
    NoInstallments,
    TooManyInstallments,
    DoesNotAddUp {
        total_cents: i64,
        scheduled_cents: i64,
    },
    FirstPaymentInThePast,
    PlanAlreadyOpen,
    UnknownPlan,
    PlanAlreadyEnded,
    ReasonRequired,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for PaymentPlanError {
    fn from(failure: rusqlite::Error) -> Self {
        PaymentPlanError::Database(failure)
    }
}

impl From<ZoneError> for PaymentPlanError {
    fn from(failure: ZoneError) -> Self {
        PaymentPlanError::Zone(failure)
    }
}

impl From<PaymentPlanError> for CommandError {
    fn from(failure: PaymentPlanError) -> Self {
        match failure {
            PaymentPlanError::Database(failure) => CommandError::Database(failure),
            PaymentPlanError::Zone(failure) => failure.into(),
            other => CommandError::PaymentPlan(other),
        }
    }
}

struct Subject {
    chart_id: String,
    office_id: String,
    responsible_person_id: String,
}

struct StoredPlan {
    id: String,
    patient_id: String,
    office_id: String,
    total_cents: i64,
    started_on: NaiveDate,
    ended_on: Option<NaiveDate>,
}

struct StoredInstallment {
    position: i64,
    kind: InstallmentKind,
    due_on: NaiveDate,
    amount_cents: i64,
}

fn can_end(ended_on: Option<NaiveDate>) -> bool {
    ended_on.is_none()
}

fn allowed_actions(ended_on: Option<NaiveDate>) -> Vec<PlanAction> {
    if can_end(ended_on) {
        vec![PlanAction::End]
    } else {
        Vec::new()
    }
}

pub fn set_up_payment_plan(
    db: &Db,
    request: &CommandRequest,
    plan: &NewPaymentPlan,
) -> Result<String, CommandError> {
    let office_ids: Vec<String> = patient_home_office(db, plan.patient_id)?
        .into_iter()
        .collect();
    commands::run_refusable_at_offices(
        db,
        SET_UP_PAYMENT_PLAN,
        request,
        Permission::MoneyReceive,
        &office_ids,
        Some(plan.patient_id),
        |db, command| set_up(db, request, plan, command.id()),
    )
}

pub fn end_payment_plan(
    db: &Db,
    request: &CommandRequest,
    plan_id: &str,
    reason: &str,
) -> Result<(), CommandError> {
    let target = load_plan_by_id(db, plan_id)?;
    let (office_ids, patient_id) = match target {
        Some(plan) => (vec![plan.office_id], Some(plan.patient_id)),
        None => (Vec::new(), None),
    };
    commands::run_refusable_at_offices(
        db,
        END_PAYMENT_PLAN,
        request,
        Permission::MoneyReceive,
        &office_ids,
        patient_id.as_deref(),
        |db, command| end(db, request, plan_id, reason, command.id()),
    )
    .map(|_| ())
}

pub fn open_plan(
    db: &Db,
    responsible_person_id: &str,
) -> Result<Option<PaymentPlan>, PaymentPlanError> {
    let Some(plan) = load_open_plan(db, responsible_person_id)? else {
        return Ok(None);
    };
    let today = local_time::local_today(db, &plan.office_id)?;
    let raw_paid =
        receipts::paid_by_person_since_cents(db, responsible_person_id, plan.started_on)?;
    let paid_cents = raw_paid.clamp(0, plan.total_cents);
    let balance_cents = plan.total_cents - paid_cents;
    let stored_installments = load_installments(db, &plan.id)?;
    let installments = derive_installments(stored_installments, paid_cents, today);
    Ok(Some(PaymentPlan {
        id: plan.id,
        patient_id: plan.patient_id,
        total_cents: plan.total_cents,
        paid_cents,
        balance_cents,
        started_on: plan.started_on,
        installments,
        allowed_actions: allowed_actions(plan.ended_on),
    }))
}

fn set_up(
    db: &Db,
    request: &CommandRequest,
    plan: &NewPaymentPlan,
    command_id: &str,
) -> Result<String, PaymentPlanError> {
    let subject = subject_of(db, plan.patient_id)?.ok_or(PaymentPlanError::UnknownPatient)?;
    validate_amounts_and_count(plan)?;
    let started_on = local_time::local_today(db, &subject.office_id)?;
    if plan.first_monthly_on < started_on {
        return Err(PaymentPlanError::FirstPaymentInThePast);
    }
    if has_open_plan(db, &subject.responsible_person_id)? {
        return Err(PaymentPlanError::PlanAlreadyOpen);
    }
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO payment_plan \
         (id, position, chart_id, responsible_person_id, total_cents, started_on, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM payment_plan), \
                 ?2, ?3, ?4, ?5, ?6)",
        params![
            id,
            subject.chart_id,
            subject.responsible_person_id,
            plan.total_cents,
            SqlDate(started_on),
            command_id,
        ],
    )?;
    insert_schedule(db, &id, plan, started_on)?;
    commands::audit_success(
        db,
        request,
        SET_UP_PAYMENT_PLAN,
        PAYMENT_PLAN_TABLE,
        &id,
        Some(plan.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn validate_amounts_and_count(plan: &NewPaymentPlan) -> Result<(), PaymentPlanError> {
    if plan.total_cents <= 0 || plan.monthly_cents <= 0 || plan.down_cents < 0 {
        return Err(PaymentPlanError::AmountNotPositive);
    }
    if plan.monthly_count == 0 {
        return Err(PaymentPlanError::NoInstallments);
    }
    if plan.monthly_count > MAX_MONTHLY_COUNT {
        return Err(PaymentPlanError::TooManyInstallments);
    }
    let scheduled = i128::from(plan.down_cents)
        + i128::from(plan.monthly_count) * i128::from(plan.monthly_cents);
    if scheduled != i128::from(plan.total_cents) {
        return Err(PaymentPlanError::DoesNotAddUp {
            total_cents: plan.total_cents,
            scheduled_cents: scheduled.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        });
    }
    Ok(())
}

fn insert_schedule(
    db: &Db,
    plan_id: &str,
    plan: &NewPaymentPlan,
    started_on: NaiveDate,
) -> rusqlite::Result<()> {
    let mut position = 1_i64;
    if plan.down_cents > 0 {
        insert_installment(
            db,
            plan_id,
            position,
            InstallmentKind::Down,
            started_on,
            plan.down_cents,
        )?;
        position += 1;
    }
    for offset in 0..plan.monthly_count {
        let due_on = plan
            .first_monthly_on
            .checked_add_months(Months::new(offset))
            .expect("payment plan due date stays within supported calendar range");
        insert_installment(
            db,
            plan_id,
            position,
            InstallmentKind::Monthly,
            due_on,
            plan.monthly_cents,
        )?;
        position += 1;
    }
    Ok(())
}

fn insert_installment(
    db: &Db,
    plan_id: &str,
    position: i64,
    kind: InstallmentKind,
    due_on: NaiveDate,
    amount_cents: i64,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO payment_plan_installment \
         (payment_plan_id, position, kind, due_on, amount_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            plan_id,
            position,
            kind.as_str(),
            SqlDate(due_on),
            amount_cents
        ],
    )?;
    Ok(())
}

fn end(
    db: &Db,
    request: &CommandRequest,
    plan_id: &str,
    reason: &str,
    command_id: &str,
) -> Result<String, PaymentPlanError> {
    let stored = load_plan_by_id(db, plan_id)?.ok_or(PaymentPlanError::UnknownPlan)?;
    if !can_end(stored.ended_on) {
        return Err(PaymentPlanError::PlanAlreadyEnded);
    }
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return Err(PaymentPlanError::ReasonRequired);
    }
    let ended_on = local_time::local_today(db, &stored.office_id)?;
    db.conn().execute(
        "UPDATE payment_plan \
         SET ended_on = ?1, end_reason = ?2, ended_by_command_id = ?3 \
         WHERE id = ?4",
        params![SqlDate(ended_on), trimmed, command_id, stored.id],
    )?;
    commands::audit_success(
        db,
        request,
        END_PAYMENT_PLAN,
        PAYMENT_PLAN_TABLE,
        &stored.id,
        Some(&stored.patient_id),
        command_id,
    )?;
    Ok(stored.id)
}

fn derive_installments(
    stored: Vec<StoredInstallment>,
    paid_cents: i64,
    today: NaiveDate,
) -> Vec<Installment> {
    let mut remaining = paid_cents;
    let mut derived = Vec::with_capacity(stored.len());
    for row in stored {
        let filled = remaining.min(row.amount_cents);
        remaining -= filled;
        let standing = if filled == row.amount_cents {
            InstallmentStanding::Paid
        } else if row.due_on < today {
            InstallmentStanding::Missed
        } else {
            InstallmentStanding::Due
        };
        derived.push(Installment {
            position: row.position,
            kind: row.kind,
            due_on: row.due_on,
            amount_cents: row.amount_cents,
            paid_cents: filled,
            standing,
        });
    }
    derived
}

fn patient_home_office(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn subject_of(db: &Db, patient_id: &str) -> rusqlite::Result<Option<Subject>> {
    let Some(chart_id) = lists::office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT home_office_id, \
                    COALESCE((SELECT person_id FROM responsible_party \
                              WHERE patient_id = patient.id AND effective_to IS NULL), \
                             patient.person_id) \
             FROM patient WHERE id = ?1",
            [patient_id],
            |row| {
                Ok(Subject {
                    chart_id: chart_id.clone(),
                    office_id: row.get(0)?,
                    responsible_person_id: row.get(1)?,
                })
            },
        )
        .optional()
}

fn has_open_plan(db: &Db, responsible_person_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM payment_plan \
         WHERE responsible_person_id = ?1 AND ended_on IS NULL)",
        [responsible_person_id],
        |row| row.get(0),
    )
}

fn load_plan_by_id(db: &Db, plan_id: &str) -> rusqlite::Result<Option<StoredPlan>> {
    db.conn()
        .query_row(
            "SELECT plan.id, chart.patient_id, patient.home_office_id, \
                    plan.total_cents, plan.started_on, plan.ended_on \
             FROM payment_plan plan \
             JOIN chart ON chart.id = plan.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE plan.id = ?1",
            [plan_id],
            map_stored_plan,
        )
        .optional()
}

fn load_open_plan(db: &Db, responsible_person_id: &str) -> rusqlite::Result<Option<StoredPlan>> {
    db.conn()
        .query_row(
            "SELECT plan.id, chart.patient_id, patient.home_office_id, \
                    plan.total_cents, plan.started_on, plan.ended_on \
             FROM payment_plan plan \
             JOIN chart ON chart.id = plan.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE plan.responsible_person_id = ?1 AND plan.ended_on IS NULL",
            [responsible_person_id],
            map_stored_plan,
        )
        .optional()
}

fn map_stored_plan(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredPlan> {
    let started_on: SqlDate = row.get(4)?;
    let ended_on: Option<SqlDate> = row.get(5)?;
    Ok(StoredPlan {
        id: row.get(0)?,
        patient_id: row.get(1)?,
        office_id: row.get(2)?,
        total_cents: row.get(3)?,
        started_on: started_on.0,
        ended_on: ended_on.map(|value| value.0),
    })
}

fn load_installments(db: &Db, plan_id: &str) -> rusqlite::Result<Vec<StoredInstallment>> {
    let mut statement = db.conn().prepare(
        "SELECT position, kind, due_on, amount_cents \
         FROM payment_plan_installment \
         WHERE payment_plan_id = ?1 \
         ORDER BY position",
    )?;
    statement
        .query_map([plan_id], |row| {
            let kind_text: String = row.get(1)?;
            let due_on: SqlDate = row.get(2)?;
            Ok(StoredInstallment {
                position: row.get(0)?,
                kind: InstallmentKind::from_sql_str(&kind_text)?,
                due_on: due_on.0,
                amount_cents: row.get(3)?,
            })
        })?
        .collect()
}
