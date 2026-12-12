use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::params;

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::common::{group_by_applied_filters, office_in_scope, office_label, patient_name};
use super::financial_attribution::{
    ArCollectionLine, NO_PROVIDER, load_patient_refund_rows, provider_name, receipt_allocations,
    refund_fallback_procedure, split_pro_rata_keys,
};
use super::model::{
    Cell, Column, DefaultPeriod, Definition, Filter, GroupByOption, Period, Report, ReportDef,
    ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "provider_collections";
const ALL_KEY: &str = "all";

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
            Self::Provider(provider) => provider_name(db, provider),
            Self::OfficeProvider(office, provider) => Ok(format!(
                "{} · {}",
                office_label(db, office)?,
                provider_name(db, provider)?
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
                let provider_name = provider_name(db, &line.provider_id)?;
                grouped
                    .entry(key)
                    .or_insert_with(|| (office_name, Some(provider_name), token, Bucket::default()))
                    .3
                    .add(bucket);
            }
            Grouping::Provider => {
                let provider_name = provider_name(db, &line.provider_id)?;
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
                Column::text("office", "Location"),
                Column::text("provider", "Provider"),
            ],
            vec![Cell::Empty, Cell::Empty],
        ),
        Grouping::Provider => (
            vec![Column::text("provider", "Provider")],
            vec![Cell::Empty],
        ),
        Grouping::Office => (vec![Column::text("office", "Location")], vec![Cell::Empty]),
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
        filters: group_by_applied_filters(&DEF, request),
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
        let provider_name = provider_name(db, &line.provider_id)?;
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
        Column::date("date", "Date"),
        Column::phi_text("patient", "Patient"),
        Column::text("office", "Office"),
        Column::text("provider", "Provider"),
        Column::text("kind", "Kind"),
    ];
    columns.extend(metric_columns());

    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title(db)?),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: group_by_applied_filters(&DEF, request),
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

fn metric_columns() -> [Column; 4] {
    [
        Column::money(
            "collections",
            "Collections",
            "allocated patient and insurance receipts attributed to originating service location and provider",
        ),
        Column::money(
            "adjustments",
            "Adjustments",
            "write-offs, discounts, and patient adjustments attributed to originating service location and provider",
        ),
        Column::money(
            "refunds",
            "Refunds",
            "patient refunds and carrier recoupments reducing provider collections",
        ),
        Column::money(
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

pub(super) fn load_ar_collection_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<Vec<ArCollectionLine>> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                cmd.operation, \
                orig_cmd.operation, \
                NULL AS historical_kind, \
                COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                line.procedure_id, \
                line.claim_id, \
                COALESCE(proc_chart.patient_id, line_chart.patient_id), \
                line.credit_cents - line.debit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN command cmd ON cmd.id = entry.command_id \
         LEFT JOIN journal_entry orig ON orig.id = entry.reverses_id \
         LEFT JOIN command orig_cmd ON orig_cmd.id = orig.command_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         LEFT JOIN chart proc_chart ON proc_chart.id = proc.chart_id \
         LEFT JOIN chart line_chart ON line_chart.id = line.chart_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role = 'accounts_receivable' \
           AND (cmd.operation IN ( \
                  'post_receipt', 'apply_patient_credit', 'unapply_allocation', \
                  'post_insurance_receipt', 'apply_carrier_payment', \
                  'unpost_carrier_payment', 'post_recoupment' \
                ) \
                OR (entry.reverses_id IS NOT NULL \
                    AND orig_cmd.operation IN ('post_receipt', 'unapply_allocation'))) \
         UNION ALL \
         SELECT line.id, \
                entry.occurred_on, \
                'import_historical_lines', \
                NULL, \
                entry.historical_kind, \
                COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                line.procedure_id, \
                line.claim_id, \
                COALESCE(proc_chart.patient_id, line_chart.patient_id), \
                line.credit_cents - line.debit_cents \
         FROM journal_entry entry \
         JOIN journal_line line ON line.entry_id = entry.id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         LEFT JOIN chart proc_chart ON proc_chart.id = proc.chart_id \
         LEFT JOIN chart line_chart ON line_chart.id = line.chart_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND entry.historical_kind IN ( \
             'patient_payment', 'insurance_payment', \
             'patient_refund', 'insurance_recoupment' \
           ) \
           AND account.practice_id = entry.practice_id \
           AND account.role = 'accounts_receivable' \
         ORDER BY 1",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, i64>(10)?,
            ))
        },
    )?;
    let mut lines = Vec::new();
    for row in rows {
        let (
            line_id,
            occurred_on,
            op,
            orig_op,
            historical_kind,
            office_id,
            provider_opt,
            procedure_id,
            claim_id,
            patient_id,
            net_credit,
        ) = row?;
        if !office_in_scope(&office_id, held, office_filter) {
            continue;
        }
        lines.push(ArCollectionLine {
            line_id,
            occurred_on,
            op,
            orig_op,
            historical_kind,
            office_id,
            provider_id: provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string()),
            procedure_id,
            claim_id,
            patient_id,
            net_credit,
        });
    }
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
    for line in load_ar_collection_lines(db, practice_id, period, office_filter, held)? {
        let (kind, collections_cents, refunds_cents) =
            match (line.historical_kind.as_deref(), line.op.as_str()) {
                (Some("patient_refund"), _) => ("Refund", 0, -line.net_credit),
                (Some("insurance_recoupment"), _) | (None, "post_recoupment") => {
                    ("Recoupment", 0, -line.net_credit)
                }
                _ => ("Collection", line.net_credit, 0),
            };
        out.push(AttributedLine {
            key: format!("line:{}", line.line_id),
            occurred_on: line.occurred_on,
            office_id: line.office_id,
            provider_id: line.provider_id,
            patient_id: line.patient_id,
            kind,
            collections_cents,
            adjustments_cents: 0,
            refunds_cents,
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
         UNION ALL \
         SELECT line.id, \
                entry.occurred_on, \
                chart.patient_id, \
                COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                line.credit_cents - line.debit_cents \
         FROM journal_entry entry \
         JOIN journal_line line ON line.entry_id = entry.id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN chart ON chart.id = line.chart_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND entry.historical_kind IN ('contractual_write_off', 'adjustment') \
           AND account.practice_id = entry.practice_id \
           AND account.role = 'accounts_receivable' \
         ORDER BY 1",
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
        if !office_in_scope(&office_id, held, office_filter) {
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
    for refund in load_patient_refund_rows(db, practice_id, period)? {
        for (office_id, provider_id, share_cents) in refund_origins(
            db,
            &refund.receipt_id,
            refund.amount_cents,
            &refund.receipt_office_id,
            refund.payer_person_id.as_deref(),
            refund.occurred_on,
        )? {
            if !office_in_scope(&office_id, held, office_filter) {
                continue;
            }
            out.push(AttributedLine {
                key: format!("refund:{}:{office_id}:{provider_id}", refund.refund_id),
                occurred_on: refund.occurred_on,
                office_id,
                provider_id,
                patient_id: refund.patient_id.clone(),
                kind: "Refund",
                collections_cents: 0,
                adjustments_cents: 0,
                refunds_cents: share_cents,
            });
        }
    }
    Ok(())
}

fn refund_origins(
    db: &Db,
    receipt_id: &str,
    amount_cents: i64,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: NaiveDate,
) -> rusqlite::Result<Vec<(String, String, i64)>> {
    let mut allocs: BTreeMap<(String, String), i64> = BTreeMap::new();
    for alloc in receipt_allocations(db, receipt_id)? {
        *allocs
            .entry((alloc.office_id, alloc.provider_id))
            .or_default() += alloc.amount_cents;
    }
    if allocs.values().copied().sum::<i64>() > 0 {
        return Ok(split_pro_rata_keys(amount_cents, &allocs)
            .into_iter()
            .map(|((office_id, provider_id), cents)| (office_id, provider_id, cents))
            .collect());
    }
    if let Some((office_id, provider_id, _)) =
        refund_fallback_procedure(db, receipt_office_id, payer_person_id, occurred_on)?
    {
        return Ok(vec![(office_id, provider_id, amount_cents)]);
    }
    Ok(vec![(
        receipt_office_id.to_string(),
        NO_PROVIDER.to_string(),
        amount_cents,
    )])
}
