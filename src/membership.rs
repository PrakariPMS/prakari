use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::charges::{self, ChargeError};
use crate::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, add_years};
use crate::db::Db;
use crate::fee_catalog;
use crate::ids::new_ulid;
use crate::journal;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};

const ENROL_MEMBERSHIP: &str = "enrol_membership";
const PATIENT_MEMBERSHIP: &str = "patient_membership";
const PATIENT_TABLE: &str = "patient";
const SUBSCRIPTION_TABLE: &str = "discount_plan_subscription";
const OFFICE_CHART_ROLE: &str = "office";
const WHOLE_MOUTH: &str = "whole_mouth";
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const VIEW_LEDGER: Access = Access {
    permission: Permission::MoneyViewLedger,
    office_id: None,
};

#[derive(Debug)]
pub enum MembershipError {
    UnknownPatient,
    UnknownPlan,
    UnknownOffice,
    CoverageInForce,
    AlreadyRenewed { through: Option<NaiveDate> },
    NoFee { plan_name: String },
    Clinical(ClinicalError),
    Charge(ChargeError),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for MembershipError {
    fn from(failure: rusqlite::Error) -> Self {
        MembershipError::Database(failure)
    }
}

impl From<ZoneError> for MembershipError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => MembershipError::Database(failure),
            other => MembershipError::Zone(other),
        }
    }
}

impl From<MembershipError> for CommandError {
    fn from(failure: MembershipError) -> Self {
        match failure {
            MembershipError::Database(failure) => CommandError::Database(failure),
            MembershipError::Zone(failure) => CommandError::from(failure),
            MembershipError::Clinical(failure) => CommandError::from(failure),
            MembershipError::Charge(failure) => CommandError::from(failure),
            other => CommandError::Membership(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipAction {
    Enrol,
    Renew,
}

impl MembershipAction {
    pub fn as_str(self) -> &'static str {
        match self {
            MembershipAction::Enrol => "enrol",
            MembershipAction::Renew => "renew",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipPlanSummary {
    pub id: String,
    pub name: String,
    pub fee_cents: Option<i64>,
    pub discount_percent: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipTerm {
    pub plan: String,
    pub from: NaiveDate,
    pub to: Option<NaiveDate>,
    pub fee_open_cents: i64,
    pub charged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientMembership {
    pub plans: Vec<MembershipPlanSummary>,
    pub term: Option<MembershipTerm>,
    pub allowed_actions: Vec<MembershipAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrolledMembership {
    pub subscription_id: String,
    pub plan: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub fee_procedure_id: String,
    pub fee_cents: i64,
}

struct PlanRow {
    id: String,
    name: String,
    fee_procedure_code_id: Option<String>,
    fee_provider_id: Option<String>,
}

struct PatientContext {
    chart_id: String,
    practice_id: String,
    home_office_id: String,
}

struct TermRow {
    plan_name: String,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
    fee_procedure_id: Option<String>,
}

pub fn enrol_membership(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    discount_plan_id: &str,
    office_id: &str,
) -> Result<EnrolledMembership, CommandError> {
    let subscription_id = commands::run_refusable(
        db,
        ENROL_MEMBERSHIP,
        request,
        Access {
            permission: Permission::MoneyCharge,
            office_id: Some(office_id),
        },
        Some(patient_id),
        |db, command_id| {
            commands::require_permission(db, request.user_id, &VIEW_PATIENT)?;
            enrol_in_tx(
                db,
                request,
                patient_id,
                discount_plan_id,
                office_id,
                command_id,
            )
            .map_err(CommandError::from)
        },
    )?;
    Ok(load_enrolled(db, &subscription_id)?)
}

pub fn patient_membership(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PatientMembership, CommandError> {
    let target = ReadTarget::Scope {
        table: PATIENT_TABLE,
        id: patient_id,
    };
    commands::authorize_read(db, reader, PATIENT_MEMBERSHIP, VIEW_PATIENT, target)?;
    commands::read(db, reader, PATIENT_MEMBERSHIP, VIEW_LEDGER, target, |db| {
        load_membership(db, patient_id)
    })
}

fn enrol_in_tx(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    discount_plan_id: &str,
    office_id: &str,
    command_id: &Command,
) -> Result<String, MembershipError> {
    let practice_id = office_practice(db, office_id)?.ok_or(MembershipError::UnknownOffice)?;
    let chart_id = office_chart_for_practice(db, patient_id, &practice_id)?
        .ok_or(MembershipError::UnknownPatient)?;
    let plan =
        plan_by_id(db, discount_plan_id, &practice_id)?.ok_or(MembershipError::UnknownPlan)?;
    let today = local_time::local_today(db, office_id)?;
    if coverage_in_force(db, &chart_id, today)? {
        return Err(MembershipError::CoverageInForce);
    }
    if let Some(through) = blocking_term_through(db, &chart_id, today)? {
        return Err(MembershipError::AlreadyRenewed { through });
    }
    let (Some(fee_code_id), Some(fee_provider_id)) =
        (plan.fee_procedure_code_id, plan.fee_provider_id)
    else {
        return Err(MembershipError::NoFee {
            plan_name: plan.name,
        });
    };
    let effective_from = next_term_start(db, &chart_id, today)?;
    let effective_to = add_years(effective_from, 1);
    let procedure_id = clinical::complete(
        db,
        request,
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: &fee_code_id,
            service_date: today,
            provider_id: &fee_provider_id,
            office_id,
            target: AnatomicalTargetInput {
                numbering_system: None,
                tooth: None,
                surfaces: None,
                region_kind: Some(WHOLE_MOUTH),
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
        command_id,
    )
    .map_err(MembershipError::Clinical)?;
    charges::post(db, request, &procedure_id, command_id).map_err(|failure| match failure {
        ChargeError::NoFee | ChargeError::ZeroFee => MembershipError::NoFee {
            plan_name: plan.name.clone(),
        },
        other => MembershipError::Charge(other),
    })?;
    let subscription_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO discount_plan_subscription \
         (id, chart_id, discount_plan_id, effective_from, effective_to, fee_procedure_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            subscription_id,
            chart_id,
            plan.id,
            SqlDate(effective_from),
            SqlDate(effective_to),
            procedure_id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        ENROL_MEMBERSHIP,
        SUBSCRIPTION_TABLE,
        &subscription_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(subscription_id)
}

fn load_membership(db: &Db, patient_id: &str) -> Result<PatientMembership, MembershipError> {
    let context = patient_context(db, patient_id)?.ok_or(MembershipError::UnknownPatient)?;
    let today = local_time::local_today(db, &context.home_office_id)?;
    let plans = practice_plans(db, &context, today)?;
    let term = latest_term(db, &context.chart_id)?;
    let has_coverage = coverage_in_force(db, &context.chart_id, today)?;
    let blocked = blocking_term_through(db, &context.chart_id, today)?.is_some();
    let allowed_actions = if plans.is_empty() || has_coverage || blocked {
        Vec::new()
    } else if term.is_none() {
        vec![MembershipAction::Enrol]
    } else {
        vec![MembershipAction::Renew]
    };
    Ok(PatientMembership {
        plans,
        term,
        allowed_actions,
    })
}

fn office_practice(db: &Db, office_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()
}

fn office_chart_for_practice(
    db: &Db,
    patient_id: &str,
    practice_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart.id FROM patient \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = ?3 \
             WHERE patient.id = ?1 AND patient.practice_id = ?2",
            params![patient_id, practice_id, OFFICE_CHART_ROLE],
            |row| row.get(0),
        )
        .optional()
}

fn patient_context(db: &Db, patient_id: &str) -> rusqlite::Result<Option<PatientContext>> {
    db.conn()
        .query_row(
            "SELECT chart.id, patient.practice_id, patient.home_office_id FROM patient \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = ?2 \
             WHERE patient.id = ?1",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| {
                Ok(PatientContext {
                    chart_id: row.get(0)?,
                    practice_id: row.get(1)?,
                    home_office_id: row.get(2)?,
                })
            },
        )
        .optional()
}

fn plan_by_id(
    db: &Db,
    discount_plan_id: &str,
    practice_id: &str,
) -> rusqlite::Result<Option<PlanRow>> {
    db.conn()
        .query_row(
            "SELECT id, name, fee_procedure_code_id, fee_provider_id \
             FROM discount_plan WHERE id = ?1 AND practice_id = ?2",
            params![discount_plan_id, practice_id],
            |row| {
                Ok(PlanRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    fee_procedure_code_id: row.get(2)?,
                    fee_provider_id: row.get(3)?,
                })
            },
        )
        .optional()
}

fn practice_plans(
    db: &Db,
    context: &PatientContext,
    today: NaiveDate,
) -> rusqlite::Result<Vec<MembershipPlanSummary>> {
    let mut statement = db.conn().prepare(
        "SELECT id, name, discount_percent, fee_procedure_code_id, fee_provider_id \
         FROM discount_plan \
         WHERE practice_id = ?1 \
           AND fee_procedure_code_id IS NOT NULL \
           AND fee_provider_id IS NOT NULL \
         ORDER BY name, id",
    )?;
    let rows = statement
        .query_map([&context.practice_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(id, name, discount_percent, fee_code_id, fee_provider_id)| {
                let fee_cents = fee_catalog::chosen_fee_cents_on(
                    db,
                    &context.chart_id,
                    &fee_provider_id,
                    &fee_code_id,
                    &context.home_office_id,
                    today,
                    today,
                )?;
                Ok(MembershipPlanSummary {
                    id,
                    name,
                    fee_cents,
                    discount_percent,
                })
            },
        )
        .collect()
}

fn coverage_in_force(db: &Db, chart_id: &str, today: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS ( \
           SELECT 1 FROM coverage \
           WHERE chart_id = ?1 \
             AND effective_from <= ?2 \
             AND (effective_to IS NULL OR ?2 < effective_to) \
         )",
        params![chart_id, SqlDate(today)],
        |row| row.get(0),
    )
}

fn blocking_term_through(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<Option<Option<NaiveDate>>> {
    db.conn()
        .query_row(
            "SELECT effective_to FROM discount_plan_subscription \
             WHERE chart_id = ?1 \
               AND (effective_from > ?2 OR (effective_from <= ?2 AND effective_to IS NULL)) \
             ORDER BY effective_from DESC, id DESC LIMIT 1",
            params![chart_id, SqlDate(today)],
            |row| Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0)),
        )
        .optional()
}

fn next_term_start(db: &Db, chart_id: &str, today: NaiveDate) -> rusqlite::Result<NaiveDate> {
    let latest_end: Option<NaiveDate> = db.conn().query_row(
        "SELECT MAX(effective_to) FROM discount_plan_subscription WHERE chart_id = ?1",
        [chart_id],
        |row| Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0)),
    )?;
    Ok(latest_end.map_or(today, |end| end.max(today)))
}

fn latest_term(db: &Db, chart_id: &str) -> rusqlite::Result<Option<MembershipTerm>> {
    let row = db
        .conn()
        .query_row(
            "SELECT discount_plan.name, subscription.effective_from, subscription.effective_to, \
                    subscription.fee_procedure_id \
             FROM discount_plan_subscription subscription \
             JOIN discount_plan ON discount_plan.id = subscription.discount_plan_id \
             WHERE subscription.chart_id = ?1 \
             ORDER BY subscription.effective_from DESC, subscription.id DESC LIMIT 1",
            [chart_id],
            |row| {
                Ok(TermRow {
                    plan_name: row.get(0)?,
                    effective_from: row.get::<_, SqlDate>(1)?.0,
                    effective_to: row.get::<_, Option<SqlDate>>(2)?.map(|date| date.0),
                    fee_procedure_id: row.get(3)?,
                })
            },
        )
        .optional()?;
    row.map(|found| {
        let (fee_open_cents, charged) = match found.fee_procedure_id.as_deref() {
            Some(procedure_id) => {
                let money = journal::standing_money_on_procedure(db, procedure_id)?;
                (
                    money.receivable_cents.max(0),
                    money.production_credit_cents > 0,
                )
            }
            None => (0, false),
        };
        Ok(MembershipTerm {
            plan: found.plan_name,
            from: found.effective_from,
            to: found.effective_to,
            fee_open_cents,
            charged,
        })
    })
    .transpose()
}

fn load_enrolled(db: &Db, subscription_id: &str) -> rusqlite::Result<EnrolledMembership> {
    db.conn().query_row(
        "SELECT subscription.id, discount_plan.name, subscription.effective_from, \
                subscription.effective_to, subscription.fee_procedure_id, procedure.fee_cents \
         FROM discount_plan_subscription subscription \
         JOIN discount_plan ON discount_plan.id = subscription.discount_plan_id \
         JOIN procedure ON procedure.id = subscription.fee_procedure_id \
         WHERE subscription.id = ?1",
        [subscription_id],
        |row| {
            Ok(EnrolledMembership {
                subscription_id: row.get(0)?,
                plan: row.get(1)?,
                from: row.get::<_, SqlDate>(2)?.0,
                to: row.get::<_, SqlDate>(3)?.0,
                fee_procedure_id: row.get(4)?,
                fee_cents: row.get(5)?,
            })
        },
    )
}
