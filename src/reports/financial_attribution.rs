use std::cmp::Reverse;
use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::dates::SqlDate;
use crate::db::Db;

use super::common;
use super::model::Period;

pub(super) const NO_PROVIDER: &str = "none";
pub(super) const NO_PROVIDER_LABEL: &str = "Unattributed";

pub(super) fn provider_name(db: &Db, provider_id: &str) -> rusqlite::Result<String> {
    if provider_id == NO_PROVIDER {
        return Ok(NO_PROVIDER_LABEL.to_string());
    }
    common::provider_label(db, provider_id, NO_PROVIDER_LABEL)
}

pub(super) struct ArCollectionLine {
    pub(super) line_id: i64,
    pub(super) occurred_on: NaiveDate,
    pub(super) op: String,
    pub(super) orig_op: Option<String>,
    pub(super) historical_kind: Option<String>,
    pub(super) office_id: String,
    pub(super) provider_id: String,
    pub(super) procedure_id: Option<String>,
    pub(super) claim_id: Option<String>,
    pub(super) patient_id: Option<String>,
    pub(super) net_credit: i64,
}

pub(super) struct PatientRefundRow {
    pub(super) refund_id: String,
    pub(super) receipt_id: String,
    pub(super) amount_cents: i64,
    pub(super) receipt_office_id: String,
    pub(super) payer_person_id: Option<String>,
    pub(super) occurred_on: NaiveDate,
    pub(super) patient_id: Option<String>,
}

pub(super) struct AttributedAllocation {
    pub(super) office_id: String,
    pub(super) provider_id: String,
    pub(super) procedure_id: String,
    pub(super) amount_cents: i64,
}

pub(super) fn load_patient_refund_rows(
    db: &Db,
    practice_id: &str,
    period: &Period,
) -> rusqlite::Result<Vec<PatientRefundRow>> {
    let mut stmt = db.conn().prepare(
        "SELECT rf.id, rf.receipt_id, rf.amount_cents, r.office_id, r.payer_person_id, entry.occurred_on, \
                COALESCE( \
                  (SELECT pat.id FROM patient pat WHERE pat.person_id = r.payer_person_id ORDER BY pat.id LIMIT 1), \
                  (SELECT ch.patient_id FROM allocation alloc \
                   JOIN procedure proc ON proc.id = alloc.procedure_id \
                   JOIN chart ch ON ch.id = proc.chart_id \
                   WHERE alloc.receipt_id = r.id \
                   ORDER BY alloc.id DESC LIMIT 1) \
                ) \
         FROM refund rf \
         JOIN receipt r ON r.id = rf.receipt_id \
         JOIN journal_entry entry ON entry.command_id = rf.command_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
         ORDER BY rf.id",
    )?;
    stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok(PatientRefundRow {
                refund_id: row.get(0)?,
                receipt_id: row.get(1)?,
                amount_cents: row.get(2)?,
                receipt_office_id: row.get(3)?,
                payer_person_id: row.get(4)?,
                occurred_on: row.get::<_, SqlDate>(5)?.0,
                patient_id: row.get(6)?,
            })
        },
    )?
    .collect()
}

fn load_receipt_allocations_with_state(
    db: &Db,
    receipt_id: &str,
    standing_only: bool,
) -> rusqlite::Result<Vec<AttributedAllocation>> {
    let sql = if standing_only {
        "SELECT proc.office_id, proc.provider_id, proc.id, alloc.amount_cents \
         FROM allocation alloc \
         JOIN procedure proc ON proc.id = alloc.procedure_id \
         WHERE alloc.receipt_id = ?1 AND alloc.reversed_by_command_id IS NULL \
         ORDER BY alloc.id"
    } else {
        "SELECT proc.office_id, proc.provider_id, proc.id, alloc.amount_cents \
         FROM allocation alloc \
         JOIN procedure proc ON proc.id = alloc.procedure_id \
         WHERE alloc.receipt_id = ?1 AND alloc.reversed_by_command_id IS NOT NULL \
         ORDER BY alloc.id"
    };
    let mut stmt = db.conn().prepare_cached(sql)?;
    stmt.query_map([receipt_id], |row| {
        Ok(AttributedAllocation {
            office_id: row.get(0)?,
            provider_id: row.get(1)?,
            procedure_id: row.get(2)?,
            amount_cents: row.get(3)?,
        })
    })?
    .collect()
}

pub(super) fn receipt_allocations(
    db: &Db,
    receipt_id: &str,
) -> rusqlite::Result<Vec<AttributedAllocation>> {
    let standing = load_receipt_allocations_with_state(db, receipt_id, true)?;
    if !standing.is_empty() {
        return Ok(standing);
    }
    load_receipt_allocations_with_state(db, receipt_id, false)
}

pub(super) fn split_pro_rata_keys<K: Clone + Ord>(
    amount_cents: i64,
    shares: &BTreeMap<K, i64>,
) -> Vec<(K, i64)> {
    let total_alloc: i128 = shares.values().map(|&cents| i128::from(cents)).sum();
    if amount_cents <= 0 || total_alloc <= 0 {
        return Vec::new();
    }
    let total_refund = i128::from(amount_cents);
    let mut distributed: Vec<(K, i64, i128)> = shares
        .iter()
        .map(|(key, &alloc_cents)| {
            let numerator = total_refund * i128::from(alloc_cents);
            let base = (numerator / total_alloc) as i64;
            let remainder = numerator % total_alloc;
            (key.clone(), base, remainder)
        })
        .collect();
    let base_sum: i64 = distributed.iter().map(|(_, base, _)| *base).sum();
    let leftover = (amount_cents - base_sum).max(0) as usize;
    let mut order: Vec<usize> = (0..distributed.len()).collect();
    order.sort_by_key(|&idx| (Reverse(distributed[idx].2), idx));
    for idx in order.into_iter().take(leftover) {
        distributed[idx].1 += 1;
    }
    distributed
        .into_iter()
        .filter(|(_, cents, _)| *cents > 0)
        .map(|(key, cents, _)| (key, cents))
        .collect()
}

pub(super) fn refund_fallback_procedure(
    db: &Db,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: NaiveDate,
) -> rusqlite::Result<Option<(String, String, String)>> {
    let Some(person_id) = payer_person_id else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT proc.office_id, proc.provider_id, proc.id \
             FROM responsible_party rp \
             JOIN chart c ON c.patient_id = rp.patient_id \
             JOIN procedure proc ON proc.chart_id = c.id \
             WHERE rp.person_id = ?1 \
               AND proc.office_id = ?2 \
               AND proc.service_date <= ?3 \
             ORDER BY proc.service_date DESC, proc.id DESC LIMIT 1",
            params![person_id, receipt_office_id, SqlDate(occurred_on)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
}
