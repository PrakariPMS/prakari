use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::SqlDate;
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "provider_collections";
const NO_PROVIDER: &str = "none";
const NO_PROVIDER_LABEL: &str = "Unattributed";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '4',
    title: "Provider collections",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[
        GroupByOption {
            value: "office_provider",
            label: "By provider within location",
        },
        GroupByOption {
            value: "provider",
            label: "By provider",
        },
        GroupByOption {
            value: "office",
            label: "By location",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    OfficeProvider,
    Provider,
    Office,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some("office_provider") => Ok(Self::OfficeProvider),
            Some("provider") => Ok(Self::Provider),
            Some("office") => Ok(Self::Office),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Bucket {
    collections_cents: i64,
    adjustments_cents: i64,
    refunds_cents: i64,
}

impl Bucket {
    fn net_cents(self) -> i64 {
        self.collections_cents - self.adjustments_cents - self.refunds_cents
    }

    fn add(&mut self, other: Self) {
        self.collections_cents += other.collections_cents;
        self.adjustments_cents += other.adjustments_cents;
        self.refunds_cents += other.refunds_cents;
    }
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let entries = load_buckets(
        db,
        &practice_id,
        &period,
        request.office_id.as_deref(),
        held,
    )?;

    let mut grouped: BTreeMap<String, (String, Option<String>, Bucket)> = BTreeMap::new();
    for ((office_id, provider_id), bucket) in entries {
        match grouping {
            Grouping::OfficeProvider => {
                let key = format!("{office_id}:{provider_id}");
                let office_name = office_label(db, &office_id)?;
                let provider_name = provider_label(db, &provider_id)?;
                grouped
                    .entry(key)
                    .or_insert_with(|| (office_name, Some(provider_name), Bucket::default()))
                    .2
                    .add(bucket);
            }
            Grouping::Provider => {
                let provider_name = provider_label(db, &provider_id)?;
                grouped
                    .entry(provider_id)
                    .or_insert_with(|| (provider_name, None, Bucket::default()))
                    .2
                    .add(bucket);
            }
            Grouping::Office => {
                let office_name = office_label(db, &office_id)?;
                grouped
                    .entry(office_id)
                    .or_insert_with(|| (office_name, None, Bucket::default()))
                    .2
                    .add(bucket);
            }
        }
    }

    let mut sorted: Vec<(String, String, Option<String>, Bucket)> = grouped
        .into_iter()
        .map(|(k, (a, b, bucket))| (k, a, b, bucket))
        .collect();
    sorted.sort_by(|l, r| (&l.1, &l.2, &l.0).cmp(&(&r.1, &r.2, &r.0)));

    let mut total = Bucket::default();
    let mut rows = Vec::with_capacity(sorted.len());
    for (key, primary, secondary, bucket) in sorted {
        total.add(bucket);
        let mut cells = vec![Cell::Text(primary)];
        if let Some(sec) = secondary {
            cells.push(Cell::Text(sec));
        }
        cells.push(Cell::Number(bucket.collections_cents));
        cells.push(Cell::Number(bucket.adjustments_cents));
        cells.push(Cell::Number(bucket.refunds_cents));
        cells.push(Cell::Number(bucket.net_cents()));
        rows.push(Row {
            key,
            cells,
            drill: None,
            patient_id: None,
        });
    }

    let (mut columns, mut totals) = match grouping {
        Grouping::OfficeProvider => (
            vec![
                text_column("office", "Location"),
                text_column("provider", "Provider"),
            ],
            vec![Cell::Empty, Cell::Empty],
        ),
        Grouping::Provider => (vec![text_column("provider", "Provider")], vec![Cell::Empty]),
        Grouping::Office => (vec![text_column("office", "Location")], vec![Cell::Empty]),
    };
    columns.extend([
        money_column("collections", "Collections", "allocated patient and insurance receipts attributed to originating service location and provider"),
        money_column("adjustments", "Adjustments", "write-offs, discounts, and patient adjustments attributed to originating service location and provider"),
        money_column("refunds", "Refunds", "patient refunds and carrier recoupments reducing provider collections"),
        money_column("net", "Net collections", "collections less adjustments and refunds"),
    ]);
    totals.extend([
        Cell::Number(total.collections_cents),
        Cell::Number(total.adjustments_cents),
        Cell::Number(total.refunds_cents),
        Cell::Number(total.net_cents()),
    ]);

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: request
            .group_by
            .iter()
            .map(|value| AppliedFilter {
                name: Filter::GroupBy.name().to_string(),
                value: value.clone(),
                label: DEF
                    .group_by
                    .iter()
                    .find(|option| option.value == value)
                    .map(|option| option.label.to_string())
                    .unwrap_or_else(|| format!("By {value}")),
            })
            .collect(),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: None,
        definitions: vec![
            Definition {
                term: "Collections".to_string(),
                text: "Patient and insurance receipts allocated to procedures, attributed to the location where the service was performed and the treating provider.".to_string(),
            },
            Definition {
                term: "Adjustments".to_string(),
                text: "Contractual write-offs, discounts, and patient adjustments reducing the provider's net collections at the service location.".to_string(),
            },
            Definition {
                term: "Refunds".to_string(),
                text: "Patient refunds and carrier recoupments reducing the originating provider's collections at the service location.".to_string(),
            },
            Definition {
                term: "Net collections".to_string(),
                text: "Collections less adjustments and refunds, ready for provider payroll export.".to_string(),
            },
        ],
        drilled: false,
    })
}

fn load_buckets(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<BTreeMap<(String, String), Bucket>> {
    let mut map: BTreeMap<(String, String), Bucket> = BTreeMap::new();
    let keep_office = |office_id: &str| -> bool {
        held.contains(office_id) && office_filter.is_none_or(|wanted| wanted == office_id)
    };

    let mut coll_stmt = db.conn().prepare(
        "SELECT COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                command.operation, \
                line.credit_cents - line.debit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN command ON command.id = entry.command_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role = 'accounts_receivable' \
           AND command.operation IN ( \
             'post_receipt', 'apply_patient_credit', 'post_insurance_receipt', \
             'apply_carrier_payment', 'unpost_carrier_payment', 'reverse_receipt', \
             'unapply_receipt_allocation', 'post_recoupment' \
           ) \
         ORDER BY line.id",
    )?;
    let coll_rows = coll_stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    )?;
    for row in coll_rows {
        let (office_id, provider_opt, op, net_credit) = row?;
        if !keep_office(&office_id) {
            continue;
        }
        let provider_id = provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string());
        let bucket = map.entry((office_id, provider_id)).or_default();
        if op == "post_recoupment" {
            bucket.refunds_cents += -net_credit;
        } else {
            bucket.collections_cents += net_credit;
        }
    }

    let mut adj_stmt = db.conn().prepare(
        "SELECT COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id, \
                  (SELECT recent.provider_id FROM procedure recent \
                   WHERE recent.chart_id = line.chart_id \
                     AND recent.office_id = line.office_id \
                     AND recent.service_date <= entry.occurred_on \
                   ORDER BY recent.service_date DESC, recent.id DESC LIMIT 1)), \
                line.debit_cents - line.credit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role IN ('contractual_write_off', 'discount') \
         ORDER BY line.id",
    )?;
    let adj_rows = adj_stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    for row in adj_rows {
        let (office_id, provider_opt, net_debit) = row?;
        if !keep_office(&office_id) {
            continue;
        }
        let provider_id = provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string());
        map.entry((office_id, provider_id))
            .or_default()
            .adjustments_cents += net_debit;
    }

    let mut refund_stmt = db.conn().prepare(
        "SELECT rf.id, rf.receipt_id, rf.amount_cents, r.office_id, r.payer_person_id, entry.occurred_on \
         FROM refund rf \
         JOIN receipt r ON r.id = rf.receipt_id \
         JOIN journal_entry entry ON entry.command_id = rf.command_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
         ORDER BY rf.id",
    )?;
    let refund_rows = refund_stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, SqlDate>(5)?.0,
            ))
        },
    )?;
    for row in refund_rows {
        let (_refund_id, receipt_id, amount_cents, receipt_office_id, payer_person_id, occurred_on) =
            row?;
        let origin = refund_origin(
            db,
            &receipt_id,
            &receipt_office_id,
            payer_person_id.as_deref(),
            occurred_on,
        )?;
        let (office_id, provider_id) = origin;
        if !keep_office(&office_id) {
            continue;
        }
        map.entry((office_id, provider_id))
            .or_default()
            .refunds_cents += amount_cents;
    }

    Ok(map)
}

fn refund_origin(
    db: &Db,
    receipt_id: &str,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: chrono::NaiveDate,
) -> rusqlite::Result<(String, String)> {
    let from_alloc: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT proc.office_id, proc.provider_id \
             FROM allocation alloc \
             JOIN procedure proc ON proc.id = alloc.procedure_id \
             WHERE alloc.receipt_id = ?1 \
             ORDER BY alloc.id DESC LIMIT 1",
            [receipt_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some(pair) = from_alloc {
        return Ok(pair);
    }
    if let Some(person_id) = payer_person_id {
        let from_payer: Option<(String, String)> = db
            .conn()
            .query_row(
                "SELECT proc.office_id, proc.provider_id \
                 FROM responsible_party rp \
                 JOIN chart c ON c.patient_id = rp.patient_id \
                 JOIN procedure proc ON proc.chart_id = c.id \
                 WHERE rp.person_id = ?1 \
                   AND proc.office_id = ?2 \
                   AND proc.service_date <= ?3 \
                 ORDER BY proc.service_date DESC, proc.id DESC LIMIT 1",
                params![person_id, receipt_office_id, SqlDate(occurred_on)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some(pair) = from_payer {
            return Ok(pair);
        }
    }
    Ok((receipt_office_id.to_string(), NO_PROVIDER.to_string()))
}

fn office_label(db: &Db, office_id: &str) -> rusqlite::Result<String> {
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

fn provider_label(db: &Db, provider_id: &str) -> rusqlite::Result<String> {
    if provider_id == NO_PROVIDER {
        return Ok(NO_PROVIDER_LABEL.to_string());
    }
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| NO_PROVIDER_LABEL.to_string()))
}

fn text_column(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi: false,
    }
}

fn money_column(key: &str, label: &str, basis: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Money,
        basis: Some(basis.to_string()),
        phi: false,
    }
}
