use std::collections::BTreeSet;

use rusqlite::OptionalExtension;

use crate::dates::date_text;
use crate::db::Db;
use crate::patients;

use super::model::{AppliedFilter, Cell, Filter, Period, ReportDef, ReportError, ReportRequest};

pub(super) const BASIS_POINTS_SCALE: i128 = 10_000;

pub(super) fn local_day_bounds(period: &Period) -> (String, String) {
    let from = date_text(period.from);
    let to_exclusive = period
        .to
        .succ_opt()
        .map(date_text)
        .unwrap_or_else(|| format!("{}~", date_text(period.to)));
    (from, to_exclusive)
}

pub(super) fn office_in_scope(
    office_id: &str,
    held: &BTreeSet<String>,
    requested: Option<&str>,
) -> bool {
    held.contains(office_id) && requested.is_none_or(|wanted| wanted == office_id)
}

pub(super) fn scoped_offices(held: &BTreeSet<String>, requested: Option<&str>) -> Vec<String> {
    match requested {
        Some(id) if held.contains(id) => vec![id.to_string()],
        Some(_) => Vec::new(),
        None => held.iter().cloned().collect(),
    }
}

pub(super) fn basis_points_cell(numerator: i64, denominator: i64) -> Cell {
    if denominator <= 0 {
        return Cell::Empty;
    }
    let abs_num = i128::from(numerator.unsigned_abs());
    let den = i128::from(denominator);
    let bp = ((abs_num * BASIS_POINTS_SCALE + den / 2) / den) as i64;
    Cell::Number(if numerator < 0 { -bp } else { bp })
}

pub(super) fn checked_rate_basis_points(
    numerator: i64,
    denominator: i64,
    field: &'static str,
) -> Result<Cell, ReportError> {
    if denominator <= 0 {
        return Ok(Cell::Empty);
    }
    let denom = i128::from(denominator);
    let abs_scaled = i128::from(numerator.unsigned_abs())
        .checked_mul(BASIS_POINTS_SCALE)
        .ok_or(ReportError::Invalid(field))?;
    let quotient = abs_scaled / denom;
    let remainder = abs_scaled % denom;
    let rounded = if remainder * 2 >= denom {
        quotient.checked_add(1).ok_or(ReportError::Invalid(field))?
    } else {
        quotient
    };
    let signed = if numerator < 0 { -rounded } else { rounded };
    let value = i64::try_from(signed).map_err(|_| ReportError::Invalid(field))?;
    Ok(Cell::Number(value))
}

pub(super) fn group_by_filter(def: &ReportDef, value: &str) -> AppliedFilter {
    let label = def
        .group_by
        .iter()
        .find(|option| option.value == value)
        .map(|option| option.label.to_string())
        .unwrap_or_else(|| format!("By {value}"));
    AppliedFilter {
        name: Filter::GroupBy.name().to_string(),
        value: value.to_string(),
        label,
    }
}

pub(super) fn group_by_applied_filters(
    def: &ReportDef,
    request: &ReportRequest,
) -> Vec<AppliedFilter> {
    request
        .group_by
        .iter()
        .map(|value| group_by_filter(def, value))
        .collect()
}

pub(super) fn office_label(db: &Db, office_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| office_id.to_string()))
}

pub(super) fn provider_label(
    db: &Db,
    provider_id: &str,
    fallback: &str,
) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| fallback.to_string()))
}

pub(super) fn user_label(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(name.unwrap_or_else(|| user_id.to_string()))
}

pub(super) fn patient_name(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
    let name: Option<(String, String)> = db
        .conn()
        .prepare_cached(
            "SELECT person.first_name, person.last_name \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
        )?
        .query_row([patient_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(match name {
        Some((first, last)) => patients::display_name(&first, &last),
        None => patient_id.to_string(),
    })
}
