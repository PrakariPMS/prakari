use std::cmp::Ordering;

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::clinical::counts;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, add_years};
use crate::db::Db;
use crate::fee_catalog::{chosen_fee_cents_on, find_fee_cents};
use crate::journal::{self, JournalError, NewEntry, NewLine};
use crate::permissions::{Access, Permission};

const POST_CHARGE: &str = "post_charge";
const JOURNAL_ENTRY_TABLE: &str = "journal_entry";
const OFFICE_CHART_ROLE: &str = "office";
const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const PRODUCTION: &str = "production";
const SALES_TAX_PAYABLE: &str = "sales_tax_payable";
const DISCOUNT: &str = "discount";
const CONTRACTUAL_WRITE_OFF: &str = "contractual_write_off";
const PRIMARY_ORDINAL: &str = "primary";
const DHMO_PLAN_KIND: &str = "dhmo";
const BASIS_POINTS_PER_WHOLE: i64 = 10_000;
const PERCENT_WHOLE: i64 = 100;

#[derive(Debug)]
pub enum ChargeError {
    UnknownProcedure,
    ProcedureEnteredInError,
    ProcedureAlreadyCharged,
    ImportedChartPostsNoMoney,
    NoFee,
    ZeroFee,
    NoOpenResponsibleParty,
    MissingAccount { role: &'static str },
    AmountOverflow,
    Journal(JournalError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ChargeError {
    fn from(failure: rusqlite::Error) -> Self {
        ChargeError::Database(failure)
    }
}

impl From<ChargeError> for CommandError {
    fn from(failure: ChargeError) -> Self {
        match failure {
            ChargeError::Database(failure) => CommandError::Database(failure),
            ChargeError::Journal(failure) => failure.into(),
            other => CommandError::Charge(other),
        }
    }
}

struct ChargedProcedure {
    id: String,
    chart_id: String,
    chart_role: String,
    status: String,
    patient_id: String,
    practice_id: String,
    procedure_code_id: String,
    office_id: String,
    provider_id: String,
    service_date: NaiveDate,
    is_taxed: bool,
    sales_tax_bp: i64,
}

struct Subscription {
    fee_schedule_id: String,
    annual_max_cents: Option<i64>,
    discount_percent: i64,
    fee_procedure_code_id: Option<String>,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
    discount_plan_id: String,
}

struct BenefitYear {
    starts_on: NaiveDate,
    ends_before: NaiveDate,
}

pub fn post_charge(
    db: &Db,
    request: &CommandRequest,
    procedure_id: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_procedure(db, procedure_id)?;
    let office_id = procedure_office(db, procedure_id)?;
    commands::run_refusable(
        db,
        POST_CHARGE,
        request,
        Access {
            permission: Permission::MoneyCharge,
            office_id: office_id.as_deref(),
        },
        patient_id.as_deref(),
        |db, command_id| post(db, request, procedure_id, command_id),
    )
}

pub fn post_charges(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    procedure_ids: &[&str],
) -> Result<Vec<String>, CommandError> {
    commands::run_entry(db, request, Some(patient_id), |db| {
        procedure_ids
            .iter()
            .enumerate()
            .map(|(index, procedure_id)| {
                if patient_of_procedure(db, procedure_id)?.as_deref() != Some(patient_id) {
                    commands::require_permission(
                        db,
                        request.user_id,
                        &Access {
                            permission: Permission::MoneyCharge,
                            office_id: procedure_office(db, procedure_id)?.as_deref(),
                        },
                    )?;
                    return Err(ChargeError::UnknownProcedure.into());
                }
                let key = format!("{}:{index}", request.idempotency_key);
                let step = CommandRequest {
                    idempotency_key: &key,
                    ..*request
                };
                post_charge(db, &step, procedure_id)
            })
            .collect::<Result<Vec<_>, CommandError>>()
            .map_err(|failure| (POST_CHARGE, failure))
    })
}

pub(crate) fn post(
    db: &Db,
    request: &CommandRequest,
    procedure_id: &str,
    command_id: &str,
) -> Result<String, ChargeError> {
    let procedure = charged_procedure(db, procedure_id)?;
    if !counts(&procedure.status) {
        return Err(ChargeError::ProcedureEnteredInError);
    }
    if procedure.chart_role != OFFICE_CHART_ROLE {
        return Err(ChargeError::ImportedChartPostsNoMoney);
    }
    if journal::standing_money_on_procedure(db, procedure_id)?.production_credit_cents > 0 {
        return Err(ChargeError::ProcedureAlreadyCharged);
    }
    let fee_cents = charge_fee_cents(db, &procedure)?;
    let responsible_person_id = open_responsible_person(db, &procedure.patient_id)?;
    let sales_tax_cents = if procedure.is_taxed {
        sales_tax_cents(fee_cents, procedure.sales_tax_bp)?
    } else {
        0
    };
    let discount_cents = discount_cents(db, &procedure, fee_cents)?;
    let write_off_cents = dhmo_write_off_cents(db, &procedure, fee_cents, discount_cents)?;
    let practice_id = procedure.practice_id.as_str();
    let receivable = account_id(db, practice_id, ACCOUNTS_RECEIVABLE)?;
    let production = account_id(db, practice_id, PRODUCTION)?;
    let on_procedure = NewLine {
        office_id: &procedure.office_id,
        chart_id: Some(&procedure.chart_id),
        procedure_id: Some(&procedure.id),
        ..NewLine::default()
    };
    let receivable_line = NewLine {
        account_id: &receivable,
        responsible_person_id: Some(&responsible_person_id),
        ..on_procedure
    };
    let mut lines = vec![
        NewLine {
            debit_cents: fee_cents,
            ..receivable_line
        },
        NewLine {
            account_id: &production,
            provider_id: Some(&procedure.provider_id),
            credit_cents: fee_cents,
            ..on_procedure
        },
    ];
    let sales_tax_payable = optional_account(db, practice_id, SALES_TAX_PAYABLE, sales_tax_cents)?;
    if let Some(sales_tax_payable) = &sales_tax_payable {
        lines.push(NewLine {
            debit_cents: sales_tax_cents,
            ..receivable_line
        });
        lines.push(NewLine {
            account_id: sales_tax_payable,
            credit_cents: sales_tax_cents,
            ..on_procedure
        });
    }
    let discount = optional_account(db, practice_id, DISCOUNT, discount_cents)?;
    if let Some(discount) = &discount {
        lines.push(NewLine {
            account_id: discount,
            debit_cents: discount_cents,
            ..on_procedure
        });
        lines.push(NewLine {
            credit_cents: discount_cents,
            ..receivable_line
        });
    }
    let contractual_write_off =
        optional_account(db, practice_id, CONTRACTUAL_WRITE_OFF, write_off_cents)?;
    if let Some(contractual_write_off) = &contractual_write_off {
        lines.push(NewLine {
            account_id: contractual_write_off,
            provider_id: Some(&procedure.provider_id),
            debit_cents: write_off_cents,
            ..on_procedure
        });
        lines.push(NewLine {
            credit_cents: write_off_cents,
            ..receivable_line
        });
    }
    let entry_id = journal::post_entry(
        db,
        &NewEntry {
            practice_id,
            occurred_on: procedure.service_date,
            command_id,
            lines: &lines,
        },
    )
    .map_err(ChargeError::Journal)?;
    commands::audit_success(
        db,
        request,
        POST_CHARGE,
        JOURNAL_ENTRY_TABLE,
        &entry_id,
        Some(&procedure.patient_id),
        command_id,
    )?;
    Ok(entry_id)
}

fn procedure_office(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office_id FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn patient_of_procedure(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart.patient_id FROM procedure \
             JOIN chart ON chart.id = procedure.chart_id WHERE procedure.id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

fn charged_procedure(db: &Db, procedure_id: &str) -> Result<ChargedProcedure, ChargeError> {
    db.conn()
        .query_row(
            "SELECT procedure.id, chart.id, chart.role, procedure.status, patient.id, patient.practice_id, \
                    procedure.procedure_code_id, procedure.office_id, procedure.provider_id, \
                    procedure.service_date, procedurecode.is_taxed, office.sales_tax_bp \
             FROM procedure \
             JOIN chart ON chart.id = procedure.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
             JOIN office ON office.id = procedure.office_id \
             WHERE procedure.id = ?1",
            [procedure_id],
            |row| {
                Ok(ChargedProcedure {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    chart_role: row.get(2)?,
                    status: row.get(3)?,
                    patient_id: row.get(4)?,
                    practice_id: row.get(5)?,
                    procedure_code_id: row.get(6)?,
                    office_id: row.get(7)?,
                    provider_id: row.get(8)?,
                    service_date: row.get::<_, SqlDate>(9)?.0,
                    is_taxed: row.get(10)?,
                    sales_tax_bp: row.get(11)?,
                })
            },
        )
        .optional()?
        .ok_or(ChargeError::UnknownProcedure)
}

fn charge_fee_cents(db: &Db, procedure: &ChargedProcedure) -> Result<i64, ChargeError> {
    let fee_cents = chosen_fee_cents_on(
        db,
        &procedure.chart_id,
        &procedure.provider_id,
        &procedure.procedure_code_id,
        &procedure.office_id,
        procedure.service_date,
        procedure.service_date,
    )?
    .ok_or(ChargeError::NoFee)?;
    if fee_cents == 0 {
        return Err(ChargeError::ZeroFee);
    }
    Ok(fee_cents)
}

fn catalog_fee(
    db: &Db,
    procedure: &ChargedProcedure,
    fee_schedule_id: &str,
) -> rusqlite::Result<Option<i64>> {
    find_fee_cents(
        db,
        fee_schedule_id,
        &procedure.procedure_code_id,
        &procedure.office_id,
        &procedure.provider_id,
        procedure.service_date,
    )
}

fn open_responsible_person(db: &Db, patient_id: &str) -> Result<String, ChargeError> {
    db.conn()
        .query_row(
            "SELECT person_id FROM responsible_party WHERE patient_id = ?1 AND effective_to IS NULL",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ChargeError::NoOpenResponsibleParty)
}

fn account_id(db: &Db, practice_id: &str, role: &'static str) -> Result<String, ChargeError> {
    db.conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
            [practice_id, role],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ChargeError::MissingAccount { role })
}

fn optional_account(
    db: &Db,
    practice_id: &str,
    role: &'static str,
    cents: i64,
) -> Result<Option<String>, ChargeError> {
    if cents == 0 {
        return Ok(None);
    }
    account_id(db, practice_id, role).map(Some)
}

fn sales_tax_cents(fee_cents: i64, basis_points: i64) -> Result<i64, ChargeError> {
    let scaled = fee_cents
        .checked_mul(basis_points)
        .ok_or(ChargeError::AmountOverflow)?;
    Ok(divide_rounding_half_to_even(scaled, BASIS_POINTS_PER_WHOLE))
}

fn divide_rounding_half_to_even(numerator: i64, denominator: i64) -> i64 {
    let quotient = numerator / denominator;
    let twice_remainder = 2 * (numerator % denominator);
    match twice_remainder.cmp(&denominator) {
        Ordering::Less => quotient,
        Ordering::Greater => quotient + 1,
        Ordering::Equal => quotient + quotient % 2,
    }
}

fn dhmo_write_off_cents(
    db: &Db,
    procedure: &ChargedProcedure,
    fee_cents: i64,
    discount_cents: i64,
) -> rusqlite::Result<i64> {
    let schedules: Option<(Option<String>, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT COALESCE((SELECT ipofs.allowed_fee_schedule_id \
                              FROM insurance_plan_office_fee_schedule ipofs \
                              WHERE ipofs.insurance_plan_id = plan.id \
                                AND ipofs.office_id = ?5), \
                             plan.allowed_fee_schedule_id), \
                    plan.fee_schedule_id \
             FROM coverage \
             JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             WHERE coverage.chart_id = ?1 \
               AND coverage.ordinal = ?2 \
               AND plan.plan_kind = ?3 \
               AND coverage.effective_from <= ?4 \
               AND (coverage.effective_to IS NULL OR ?4 < coverage.effective_to) \
             ORDER BY coverage.id LIMIT 1",
            params![
                procedure.chart_id,
                PRIMARY_ORDINAL,
                DHMO_PLAN_KIND,
                SqlDate(procedure.service_date),
                procedure.office_id,
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some(schedule_id) = schedules.and_then(|(allowed, fee)| allowed.or(fee)) else {
        return Ok(0);
    };
    let Some(copay_cents) = catalog_fee(db, procedure, &schedule_id)? else {
        return Ok(0);
    };
    let remaining = (fee_cents - discount_cents).max(0);
    Ok((remaining - copay_cents).max(0))
}

fn discount_cents(
    db: &Db,
    procedure: &ChargedProcedure,
    fee_cents: i64,
) -> Result<i64, ChargeError> {
    let Some(subscription) = covering_subscription(db, procedure)? else {
        return Ok(0);
    };
    if subscription.fee_procedure_code_id.as_deref() == Some(procedure.procedure_code_id.as_str()) {
        return Ok(0);
    }
    let year = benefit_year(&subscription, procedure.service_date);
    if frequency_limit_reached(db, procedure, &subscription, &year)? {
        return Ok(0);
    }
    let full_discount = match catalog_fee(db, procedure, &subscription.fee_schedule_id)? {
        Some(plan_fee_cents) => (fee_cents - plan_fee_cents).max(0),
        None => percent_discount_cents(fee_cents, subscription.discount_percent)?,
    };
    if full_discount == 0 {
        return Ok(0);
    }
    let Some(annual_max_cents) = subscription.annual_max_cents else {
        return Ok(full_discount);
    };
    let used = discount_used(db, procedure, &year)?;
    Ok(full_discount.min(annual_max_cents - used).max(0))
}

fn percent_discount_cents(fee_cents: i64, percent: i64) -> Result<i64, ChargeError> {
    if percent == 0 {
        return Ok(0);
    }
    let scaled = fee_cents
        .checked_mul(percent)
        .ok_or(ChargeError::AmountOverflow)?;
    Ok(divide_rounding_half_to_even(scaled, PERCENT_WHOLE))
}

fn covering_subscription(
    db: &Db,
    procedure: &ChargedProcedure,
) -> rusqlite::Result<Option<Subscription>> {
    db.conn()
        .query_row(
            "SELECT discount_plan.fee_schedule_id, discount_plan.annual_max_cents, \
                    discount_plan.discount_percent, discount_plan.fee_procedure_code_id, \
                    subscription.effective_from, subscription.effective_to, discount_plan.id \
             FROM discount_plan_subscription subscription \
             JOIN discount_plan ON discount_plan.id = subscription.discount_plan_id \
             WHERE subscription.chart_id = ?1 AND subscription.effective_from <= ?2 \
               AND (subscription.effective_to IS NULL OR ?2 < subscription.effective_to) \
             ORDER BY subscription.id LIMIT 1",
            params![procedure.chart_id, SqlDate(procedure.service_date)],
            |row| {
                Ok(Subscription {
                    fee_schedule_id: row.get(0)?,
                    annual_max_cents: row.get(1)?,
                    discount_percent: row.get(2)?,
                    fee_procedure_code_id: row.get(3)?,
                    effective_from: row.get::<_, SqlDate>(4)?.0,
                    effective_to: row.get::<_, Option<SqlDate>>(5)?.map(|date| date.0),
                    discount_plan_id: row.get(6)?,
                })
            },
        )
        .optional()
}

fn benefit_year(subscription: &Subscription, service_date: NaiveDate) -> BenefitYear {
    let anchor = subscription.effective_from;
    let mut years = u32::try_from(service_date.year() - anchor.year()).unwrap_or(0);
    if add_years(anchor, years) > service_date {
        years = years.saturating_sub(1);
    }
    let next_anniversary = add_years(anchor, years + 1);
    BenefitYear {
        starts_on: add_years(anchor, years),
        ends_before: subscription
            .effective_to
            .map_or(next_anniversary, |term| term.min(next_anniversary)),
    }
}

fn frequency_limit_reached(
    db: &Db,
    procedure: &ChargedProcedure,
    subscription: &Subscription,
    year: &BenefitYear,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS ( \
           SELECT 1 FROM discount_plan_frequency_limit frequency_limit \
           JOIN frequency_category_code own ON own.category = frequency_limit.category \
                                           AND own.procedure_code_id = :code \
           WHERE frequency_limit.discount_plan_id = :plan \
             AND frequency_limit.max_per_year <= ( \
               SELECT COUNT(*) FROM procedure done \
               JOIN frequency_category_code done_category \
                 ON done_category.category = frequency_limit.category \
                AND done_category.procedure_code_id = done.procedure_code_id \
               WHERE done.chart_id = :chart AND done.id <> :procedure \
                 AND done.status = :completed \
                 AND done.service_date >= :starts_on AND done.service_date < :ends_before))",
        rusqlite::named_params! {
            ":code": procedure.procedure_code_id,
            ":plan": subscription.discount_plan_id,
            ":chart": procedure.chart_id,
            ":procedure": procedure.id,
            ":completed": COMPLETED_STATUS,
            ":starts_on": SqlDate(year.starts_on),
            ":ends_before": SqlDate(year.ends_before),
        },
        |row| row.get(0),
    )
}

fn discount_used(
    db: &Db,
    procedure: &ChargedProcedure,
    year: &BenefitYear,
) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COALESCE(SUM(line.debit_cents), 0) FROM journal_line line \
         JOIN account ON account.id = line.account_id AND account.role = :discount \
         JOIN procedure discounted ON discounted.id = line.procedure_id \
         WHERE discounted.chart_id = :chart AND discounted.id <> :procedure \
           AND discounted.service_date >= :starts_on AND discounted.service_date < :ends_before",
        rusqlite::named_params! {
            ":discount": DISCOUNT,
            ":chart": procedure.chart_id,
            ":procedure": procedure.id,
            ":starts_on": SqlDate(year.starts_on),
            ":ends_before": SqlDate(year.ends_before),
        },
        |row| row.get(0),
    )
}
