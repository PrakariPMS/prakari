use chrono::{Months, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::dates::{SqlDate, no_date};
use crate::db::Db;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LimitHit {
    pub carrier: String,
    pub category: String,
    pub max_count: i64,
    pub window_months: i64,
    pub same_tooth: bool,
    pub last_on: NaiveDate,
    pub last_tooth: Option<String>,
}

pub(crate) enum Target<'a> {
    PlanItem(&'a str),
    Procedure(&'a str),
}

pub(crate) struct Subject<'a> {
    pub chart_id: &'a str,
    pub target: Target<'a>,
    pub procedure_code_id: &'a str,
    pub phase_on: NaiveDate,
}

struct Rule {
    carrier: String,
    category: String,
    max_count: i64,
    window_months: i64,
    same_tooth: bool,
}

struct Done {
    service_date: NaiveDate,
    tooth: Option<String>,
}

pub(crate) fn reached(
    db: &Db,
    insurance_plan_id: &str,
    subject: &Subject<'_>,
) -> rusqlite::Result<Option<LimitHit>> {
    let tooth = target_tooth(db, &subject.target)?;
    for rule in rules(db, insurance_plan_id, subject.procedure_code_id)? {
        let done = done_in_window(db, &rule, subject, tooth.as_deref())?;
        let enough = usize::try_from(rule.max_count).is_ok_and(|count| done.len() >= count);
        if let (true, Some(last)) = (enough, done.into_iter().next()) {
            return Ok(Some(LimitHit {
                carrier: rule.carrier,
                category: rule.category,
                max_count: rule.max_count,
                window_months: rule.window_months,
                same_tooth: rule.same_tooth,
                last_on: last.service_date,
                last_tooth: last.tooth,
            }));
        }
    }
    Ok(None)
}

fn target_tooth(db: &Db, target: &Target<'_>) -> rusqlite::Result<Option<String>> {
    let (owner_column, owner_id) = match target {
        Target::PlanItem(plan_item_id) => ("plan_item_id", plan_item_id),
        Target::Procedure(procedure_id) => ("procedure_id", procedure_id),
    };
    db.conn()
        .query_row(
            &format!(
                "SELECT tooth FROM anatomical_target WHERE {owner_column} = ?1 AND tooth IS NOT NULL"
            ),
            [owner_id],
            |row| row.get(0),
        )
        .optional()
}

fn rules(db: &Db, insurance_plan_id: &str, procedure_code_id: &str) -> rusqlite::Result<Vec<Rule>> {
    db.conn()
        .prepare(
            "SELECT carrier.name, frequency_limit.category, frequency_limit.max_count, \
                    frequency_limit.window_months, frequency_limit.same_tooth \
             FROM insurance_plan_frequency_limit frequency_limit \
             JOIN insurance_plan plan ON plan.id = frequency_limit.insurance_plan_id \
             JOIN carrier ON carrier.id = plan.carrier_id \
             JOIN frequency_category_code category \
               ON category.category = frequency_limit.category \
              AND category.procedure_code_id = ?2 \
             WHERE frequency_limit.insurance_plan_id = ?1 \
             ORDER BY frequency_limit.id",
        )?
        .query_map(params![insurance_plan_id, procedure_code_id], |row| {
            Ok(Rule {
                carrier: row.get(0)?,
                category: row.get(1)?,
                max_count: row.get(2)?,
                window_months: row.get(3)?,
                same_tooth: row.get(4)?,
            })
        })?
        .collect()
}

fn own_procedure_id<'a>(target: &Target<'a>) -> Option<&'a str> {
    match target {
        Target::PlanItem(_) => None,
        Target::Procedure(procedure_id) => Some(procedure_id),
    }
}

fn window_start(phase_on: NaiveDate, window_months: i64) -> NaiveDate {
    u32::try_from(window_months)
        .ok()
        .and_then(|months| phase_on.checked_sub_months(Months::new(months)))
        .unwrap_or_else(no_date)
}

fn done_in_window(
    db: &Db,
    rule: &Rule,
    subject: &Subject<'_>,
    tooth: Option<&str>,
) -> rusqlite::Result<Vec<Done>> {
    db.conn()
        .prepare(
            "SELECT DISTINCT done.id, done.service_date, target.tooth \
             FROM procedure done \
             JOIN frequency_category_code category \
               ON category.category = :category \
              AND category.procedure_code_id = done.procedure_code_id \
             LEFT JOIN anatomical_target target ON target.procedure_id = done.id \
             WHERE done.chart_id = :chart AND done.status = :completed \
               AND done.service_date > :window_start AND done.service_date <= :phase_on \
               AND (:same_tooth = 0 OR target.tooth = :tooth) \
               AND done.id IS NOT :own \
             ORDER BY done.service_date DESC, done.id DESC",
        )?
        .query_map(
            rusqlite::named_params! {
                ":category": rule.category,
                ":chart": subject.chart_id,
                ":completed": COMPLETED_STATUS,
                ":window_start": SqlDate(window_start(subject.phase_on, rule.window_months)),
                ":phase_on": SqlDate(subject.phase_on),
                ":same_tooth": rule.same_tooth,
                ":tooth": tooth,
                ":own": own_procedure_id(&subject.target),
            },
            |row| {
                Ok(Done {
                    service_date: row.get::<_, SqlDate>(1)?.0,
                    tooth: row.get(2)?,
                })
            },
        )?
        .collect()
}
