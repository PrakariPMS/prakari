use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "provider_collections";
const ALL_KEY: &str = "all";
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
    row_audit_table: Some("patient"),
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

enum Drill {
    All,
    Office(String),
    Provider(String),
    OfficeProvider(String, String),
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        if let Some(office) = token.strip_prefix("office:") {
            return (!office.is_empty()).then(|| Self::Office(office.to_string()));
        }
        if let Some(provider) = token.strip_prefix("provider:") {
            return (!provider.is_empty()).then(|| Self::Provider(provider.to_string()));
        }
        if let Some(rest) = token.strip_prefix("office_provider:") {
            let (office, provider) = rest.split_once(':')?;
            return (!office.is_empty() && !provider.is_empty())
                .then(|| Self::OfficeProvider(office.to_string(), provider.to_string()));
        }
        None
    }

    fn matches(&self, line: &AttributedLine) -> bool {
        match self {
            Self::All => true,
            Self::Office(office) => line.office_id == *office,
            Self::Provider(provider) => line.provider_id == *provider,
            Self::OfficeProvider(office, provider) => {
                line.office_id == *office && line.provider_id == *provider
            }
        }
    }

    fn title(&self, db: &Db) -> rusqlite::Result<String> {
        match self {
            Self::All => Ok("All locations & providers".to_string()),
            Self::Office(office) => office_label(db, office),
            Self::Provider(provider) => provider_label(db, provider),
            Self::OfficeProvider(office, provider) => Ok(format!(
                "{} · {}",
                office_label(db, office)?,
                provider_label(db, provider)?
            )),
        }
    }
}

struct AttributedLine {
    key: String,
    occurred_on: NaiveDate,
    office_id: String,
    provider_id: String,
    patient_id: Option<String>,
    kind: &'static str,
    collections_cents: i64,
    adjustments_cents: i64,
    refunds_cents: i64,
}

impl AttributedLine {
    fn bucket(&self) -> Bucket {
        Bucket {
            collections_cents: self.collections_cents,
            adjustments_cents: self.adjustments_cents,
            refunds_cents: self.refunds_cents,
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
    let drill = request
        .drill
        .as_deref()
        .map(|token| Drill::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let lines = load_lines(
        db,
        &practice_id,
        &period,
        request.office_id.as_deref(),
        held,
    )?;

    if let Some(drill) = &drill {
        return build_drill(db, request, &period, &lines, drill);
    }

    let mut grouped: BTreeMap<String, (String, Option<String>, String, Bucket)> = BTreeMap::new();
    for line in &lines {
        let bucket = line.bucket();
        match grouping {
            Grouping::OfficeProvider => {
                let key = format!("{}:{}", line.office_id, line.provider_id);
                let token = format!("office_provider:{}:{}", line.office_id, line.provider_id);
                let office_name = office_label(db, &line.office_id)?;
                let provider_name = provider_label(db, &line.provider_id)?;
                grouped
                    .entry(key)
                    .or_insert_with(|| (office_name, Some(provider_name), token, Bucket::default()))
                    .3
                    .add(bucket);
            }
            Grouping::Provider => {
                let provider_name = provider_label(db, &line.provider_id)?;
                let token = format!("provider:{}", line.provider_id);
                grouped
                    .entry(line.provider_id.clone())
                    .or_insert_with(|| (provider_name, None, token, Bucket::default()))
                    .3
                    .add(bucket);
            }
            Grouping::Office => {
                let office_name = office_label(db, &line.office_id)?;
                let token = format!("office:{}", line.office_id);
                grouped
                    .entry(line.office_id.clone())
                    .or_insert_with(|| (office_name, None, token, Bucket::default()))
                    .3
                    .add(bucket);
            }
        }
    }

    let mut sorted: Vec<(String, String, Option<String>, String, Bucket)> = grouped
        .into_iter()
        .map(|(k, (a, b, token, bucket))| (k, a, b, token, bucket))
        .collect();
    sorted.sort_by(|l, r| (&l.1, &l.2, &l.0).cmp(&(&r.1, &r.2, &r.0)));

    let mut total = Bucket::default();
    let mut rows = Vec::with_capacity(sorted.len());
    for (key, primary, secondary, token, bucket) in sorted {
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
            drill: Some(token),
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
    columns.extend(metric_columns());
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
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(),
        drilled: false,
    })
}

fn build_drill(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    lines: &[AttributedLine],
    drill: &Drill,
) -> Result<Report, ReportError> {
    let mut matched: Vec<&AttributedLine> =
        lines.iter().filter(|line| drill.matches(line)).collect();
    matched.sort_by(|left, right| {
        left.occurred_on
            .cmp(&right.occurred_on)
            .then_with(|| left.key.cmp(&right.key))
    });

    let mut total = Bucket::default();
    let mut rows = Vec::with_capacity(matched.len());
    for line in matched {
        let bucket = line.bucket();
        total.add(bucket);
        let patient_cell = match &line.patient_id {
            Some(id) => Cell::Text(patient_name(db, id)?),
            None => Cell::Empty,
        };
        let office_name = office_label(db, &line.office_id)?;
        let provider_name = provider_label(db, &line.provider_id)?;
        rows.push(Row {
            key: line.key.clone(),
            cells: vec![
                Cell::Text(date_text(line.occurred_on)),
                patient_cell,
                Cell::Text(office_name),
                Cell::Text(provider_name),
                Cell::Text(line.kind.to_string()),
                Cell::Number(bucket.collections_cents),
                Cell::Number(bucket.adjustments_cents),
                Cell::Number(bucket.refunds_cents),
                Cell::Number(bucket.net_cents()),
            ],
            drill: None,
            patient_id: line.patient_id.clone(),
        });
    }

    let mut columns = vec![
        date_column("date", "Date"),
        phi_text_column("patient", "Patient"),
        text_column("office", "Office"),
        text_column("provider", "Provider"),
        text_column("kind", "Kind"),
    ];
    columns.extend(metric_columns());

    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title(db)?),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total.collections_cents),
            Cell::Number(total.adjustments_cents),
            Cell::Number(total.refunds_cents),
            Cell::Number(total.net_cents()),
        ]),
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    })
}

fn applied_filters(request: &ReportRequest) -> Vec<AppliedFilter> {
    request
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
        .collect()
}

fn metric_columns() -> [Column; 4] {
    [
        money_column(
            "collections",
            "Collections",
            "allocated patient and insurance receipts attributed to originating service location and provider",
        ),
        money_column(
            "adjustments",
            "Adjustments",
            "write-offs, discounts, and patient adjustments attributed to originating service location and provider",
        ),
        money_column(
            "refunds",
            "Refunds",
            "patient refunds and carrier recoupments reducing provider collections",
        ),
        money_column(
            "net",
            "Net collections",
            "collections less adjustments and refunds",
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    vec![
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
            text: "Patient refunds (attributed pro-rata across the receipt's originating allocations) and carrier recoupments reducing the originating provider's collections at the service location.".to_string(),
        },
        Definition {
            term: "Net collections".to_string(),
            text: "Collections less adjustments and refunds, ready for provider payroll export.".to_string(),
        },
    ]
}

fn keep_office(office_id: &str, held: &BTreeSet<String>, office_filter: Option<&str>) -> bool {
    held.contains(office_id) && office_filter.is_none_or(|wanted| wanted == office_id)
}

fn load_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<Vec<AttributedLine>> {
    let mut lines = Vec::new();
    collection_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    adjustment_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    refund_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    Ok(lines)
}

fn collection_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<AttributedLine>,
) -> rusqlite::Result<()> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                chart.patient_id, \
                COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                command.operation, \
                line.credit_cents - line.debit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN command ON command.id = entry.command_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN chart ON chart.id = line.chart_id \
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
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
            ))
        },
    )?;
    for row in rows {
        let (line_id, occurred_on, patient_id, office_id, provider_opt, op, net_credit) = row?;
        if !keep_office(&office_id, held, office_filter) {
            continue;
        }
        let provider_id = provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string());
        let is_recoupment = op == "post_recoupment";
        out.push(AttributedLine {
            key: format!("line:{line_id}"),
            occurred_on,
            office_id,
            provider_id,
            patient_id,
            kind: if is_recoupment {
                "Recoupment"
            } else {
                "Collection"
            },
            collections_cents: if is_recoupment { 0 } else { net_credit },
            adjustments_cents: 0,
            refunds_cents: if is_recoupment { -net_credit } else { 0 },
        });
    }
    Ok(())
}

fn adjustment_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<AttributedLine>,
) -> rusqlite::Result<()> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                chart.patient_id, \
                COALESCE(proc.office_id, line.office_id), \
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
         LEFT JOIN chart ON chart.id = line.chart_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role IN ('contractual_write_off', 'discount') \
         ORDER BY line.id",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)?,
            ))
        },
    )?;
    for row in rows {
        let (line_id, occurred_on, patient_id, office_id, provider_opt, net_debit) = row?;
        if !keep_office(&office_id, held, office_filter) {
            continue;
        }
        out.push(AttributedLine {
            key: format!("line:{line_id}"),
            occurred_on,
            office_id,
            provider_id: provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string()),
            patient_id,
            kind: "Adjustment",
            collections_cents: 0,
            adjustments_cents: net_debit,
            refunds_cents: 0,
        });
    }
    Ok(())
}

fn refund_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<AttributedLine>,
) -> rusqlite::Result<()> {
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
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, SqlDate>(5)?.0,
                row.get::<_, Option<String>>(6)?,
            ))
        },
    )?;
    for row in rows {
        let (
            refund_id,
            receipt_id,
            amount_cents,
            receipt_office_id,
            payer_person_id,
            occurred_on,
            patient_id,
        ) = row?;
        for (office_id, provider_id, share_cents) in refund_origins(
            db,
            &receipt_id,
            amount_cents,
            &receipt_office_id,
            payer_person_id.as_deref(),
            occurred_on,
        )? {
            if !keep_office(&office_id, held, office_filter) {
                continue;
            }
            out.push(AttributedLine {
                key: format!("refund:{refund_id}:{office_id}:{provider_id}"),
                occurred_on,
                office_id,
                provider_id,
                patient_id: patient_id.clone(),
                kind: "Refund",
                collections_cents: 0,
                adjustments_cents: 0,
                refunds_cents: share_cents,
            });
        }
    }
    Ok(())
}

fn allocation_totals(
    db: &Db,
    receipt_id: &str,
    standing_only: bool,
) -> rusqlite::Result<BTreeMap<(String, String), i64>> {
    let filter = if standing_only {
        "alloc.reversed_by_command_id IS NULL"
    } else {
        "alloc.reversed_by_command_id IS NOT NULL"
    };
    let sql = format!(
        "SELECT proc.office_id, proc.provider_id, alloc.amount_cents \
         FROM allocation alloc \
         JOIN procedure proc ON proc.id = alloc.procedure_id \
         WHERE alloc.receipt_id = ?1 AND {filter} \
         ORDER BY alloc.id"
    );
    let mut statement = db.conn().prepare(&sql)?;
    let rows = statement.query_map([receipt_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut totals: BTreeMap<(String, String), i64> = BTreeMap::new();
    for row in rows {
        let (office_id, provider_id, cents) = row?;
        *totals.entry((office_id, provider_id)).or_default() += cents;
    }
    Ok(totals)
}

fn split_pro_rata(
    amount_cents: i64,
    shares: &BTreeMap<(String, String), i64>,
) -> Vec<(String, String, i64)> {
    let total_alloc: i128 = shares.values().map(|&cents| i128::from(cents)).sum();
    if amount_cents <= 0 || total_alloc <= 0 {
        return Vec::new();
    }
    let total_refund = i128::from(amount_cents);
    let mut distributed: Vec<((String, String), i64, i128)> = shares
        .iter()
        .map(|((office_id, provider_id), &alloc_cents)| {
            let numerator = total_refund * i128::from(alloc_cents);
            let base = (numerator / total_alloc) as i64;
            let remainder = numerator % total_alloc;
            ((office_id.clone(), provider_id.clone()), base, remainder)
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
        .map(|((office_id, provider_id), cents, _)| (office_id, provider_id, cents))
        .collect()
}

fn refund_origins(
    db: &Db,
    receipt_id: &str,
    amount_cents: i64,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: chrono::NaiveDate,
) -> rusqlite::Result<Vec<(String, String, i64)>> {
    let mut allocs = allocation_totals(db, receipt_id, true)?;
    if allocs.is_empty() {
        allocs = allocation_totals(db, receipt_id, false)?;
    }
    if allocs.values().copied().sum::<i64>() > 0 {
        return Ok(split_pro_rata(amount_cents, &allocs));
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
        if let Some((office_id, provider_id)) = from_payer {
            return Ok(vec![(office_id, provider_id, amount_cents)]);
        }
    }
    Ok(vec![(
        receipt_office_id.to_string(),
        NO_PROVIDER.to_string(),
        amount_cents,
    )])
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

fn patient_name(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
    let name: Option<(String, String)> = db
        .conn()
        .prepare_cached(
            "SELECT person.first_name, person.last_name
             FROM patient
             JOIN person ON person.id = patient.person_id
             WHERE patient.id = ?1",
        )?
        .query_row([patient_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(match name {
        Some((first, last)) => patients::display_name(&first, &last),
        None => patient_id.to_string(),
    })
}

fn phi_text_column(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi: true,
    }
}

fn date_column(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Date,
        basis: None,
        phi: false,
    }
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
