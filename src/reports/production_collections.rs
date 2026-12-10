use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::claims::ClaimState;
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text, parse_date};
use crate::db::Db;
use crate::journal::EntryState;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "production_collections";
const ALL_KEY: &str = "all";
const NO_PROVIDER: &str = "none";
const NO_PROVIDER_LABEL: &str = "Unattributed";
const SELF_PAY_KEY: &str = "self_pay";
const SELF_PAY_LABEL: &str = "Self-pay";
const RATE_SCALE: i128 = 10_000;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '5',
    title: "Production & collections",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[
        GroupByOption {
            value: "month",
            label: "By month",
        },
        GroupByOption {
            value: "provider",
            label: "By provider",
        },
        GroupByOption {
            value: "office",
            label: "By location",
        },
        GroupByOption {
            value: "office_provider",
            label: "By provider within location",
        },
        GroupByOption {
            value: "payer",
            label: "By payer",
        },
        GroupByOption {
            value: "cohort",
            label: "By service cohort",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Month,
    Provider,
    Office,
    OfficeProvider,
    Payer,
    Cohort,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None | Some("month") => Ok(Self::Month),
            Some("provider") => Ok(Self::Provider),
            Some("office") => Ok(Self::Office),
            Some("office_provider") => Ok(Self::OfficeProvider),
            Some("payer") => Ok(Self::Payer),
            Some("cohort") => Ok(Self::Cohort),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }
}

enum Drill {
    All,
    Month(String),
    Provider(String),
    Office(String),
    OfficeProvider(String, String),
    Payer(String),
    Cohort(String),
}

fn valid_year_month(text: &str) -> bool {
    text.len() == 7 && parse_date(&format!("{text}-01")).is_some()
}

fn valid_single_id(text: &str) -> bool {
    !text.is_empty() && !text.contains(':')
}

impl Drill {
    fn parse(token: &str) -> Option<Self> {
        if token == ALL_KEY {
            return Some(Self::All);
        }
        let (kind, value) = token.split_once(':')?;
        match kind {
            "month" if valid_year_month(value) => Some(Self::Month(value.to_string())),
            "provider" if valid_single_id(value) => Some(Self::Provider(value.to_string())),
            "office" if valid_single_id(value) => Some(Self::Office(value.to_string())),
            "office_provider" => {
                let (office, provider) = value.split_once(':')?;
                (valid_single_id(office) && valid_single_id(provider))
                    .then(|| Self::OfficeProvider(office.to_string(), provider.to_string()))
            }
            "payer" if valid_single_id(value) => Some(Self::Payer(value.to_string())),
            "cohort" if valid_year_month(value) => Some(Self::Cohort(value.to_string())),
            _ => None,
        }
    }

    fn matches_period(&self, line: &PeriodLine) -> bool {
        match self {
            Self::All => true,
            Self::Month(ym) => year_month(line.occurred_on) == *ym,
            Self::Provider(id) => line.provider_id == *id,
            Self::Office(id) => line.office_id == *id,
            Self::OfficeProvider(office, provider) => {
                line.office_id == *office && line.provider_id == *provider
            }
            Self::Payer(id) => line.payer_id == *id,
            Self::Cohort(_) => false,
        }
    }

    fn title(&self, db: &Db) -> rusqlite::Result<String> {
        match self {
            Self::All => Ok("All activity".to_string()),
            Self::Month(ym) => Ok(ym.clone()),
            Self::Provider(id) => provider_label(db, id),
            Self::Office(id) => office_label(db, id),
            Self::OfficeProvider(office, provider) => Ok(format!(
                "{} · {}",
                office_label(db, office)?,
                provider_label(db, provider)?
            )),
            Self::Payer(id) => payer_label(db, id),
            Self::Cohort(ym) => Ok(format!("Service cohort {ym}")),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Metrics {
    gross_production_cents: i64,
    contractual_write_offs_cents: i64,
    discounts_adjustments_cents: i64,
    patient_receipts_cents: i64,
    insurance_receipts_cents: i64,
    refunds_recoupments_cents: i64,
    cash_receipts_cents: i64,
}

impl Metrics {
    fn net_production_cents(self) -> i64 {
        self.gross_production_cents
            - self.contractual_write_offs_cents
            - self.discounts_adjustments_cents
    }

    fn net_collections_cents(self) -> i64 {
        self.patient_receipts_cents + self.insurance_receipts_cents - self.refunds_recoupments_cents
    }

    fn is_zero(self) -> bool {
        self.gross_production_cents == 0
            && self.contractual_write_offs_cents == 0
            && self.discounts_adjustments_cents == 0
            && self.patient_receipts_cents == 0
            && self.insurance_receipts_cents == 0
            && self.refunds_recoupments_cents == 0
            && self.cash_receipts_cents == 0
    }

    fn add(&mut self, other: Self) {
        self.gross_production_cents += other.gross_production_cents;
        self.contractual_write_offs_cents += other.contractual_write_offs_cents;
        self.discounts_adjustments_cents += other.discounts_adjustments_cents;
        self.patient_receipts_cents += other.patient_receipts_cents;
        self.insurance_receipts_cents += other.insurance_receipts_cents;
        self.refunds_recoupments_cents += other.refunds_recoupments_cents;
        self.cash_receipts_cents += other.cash_receipts_cents;
    }

    fn cells(self) -> Result<Vec<Cell>, ReportError> {
        let net_prod = self.net_production_cents();
        let net_coll = self.net_collections_cents();
        Ok(vec![
            Cell::Number(self.gross_production_cents),
            Cell::Number(self.contractual_write_offs_cents),
            Cell::Number(self.discounts_adjustments_cents),
            Cell::Number(net_prod),
            Cell::Number(self.patient_receipts_cents),
            Cell::Number(self.insurance_receipts_cents),
            Cell::Number(self.refunds_recoupments_cents),
            Cell::Number(net_coll),
            Cell::Number(self.cash_receipts_cents),
            rate_basis_points(net_coll, net_prod)?,
        ])
    }
}

struct PeriodLine {
    key: String,
    occurred_on: NaiveDate,
    office_id: String,
    provider_id: String,
    payer_id: String,
    patient_id: Option<String>,
    kind: &'static str,
    metrics: Metrics,
}

struct CohortProcedure {
    procedure_id: String,
    service_date: NaiveDate,
    code: String,
    office_id: String,
    provider_id: String,
    payer_id: String,
    patient_id: String,
    metrics: Metrics,
}

fn year_month(date: NaiveDate) -> String {
    format!("{}-{:02}", date.year(), date.month())
}

pub(super) fn rate_basis_points(numerator: i64, denominator: i64) -> Result<Cell, ReportError> {
    if denominator <= 0 {
        return Ok(Cell::Empty);
    }
    let denom = i128::from(denominator);
    let abs_scaled = i128::from(numerator.unsigned_abs())
        .checked_mul(RATE_SCALE)
        .ok_or(ReportError::Invalid("collection_rate"))?;
    let quotient = abs_scaled / denom;
    let remainder = abs_scaled % denom;
    let rounded = if remainder * 2 >= denom {
        quotient
            .checked_add(1)
            .ok_or(ReportError::Invalid("collection_rate"))?
    } else {
        quotient
    };
    let signed = if numerator < 0 { -rounded } else { rounded };
    i64::try_from(signed)
        .map(Cell::Number)
        .map_err(|_| ReportError::Invalid("collection_rate"))
}

pub(super) fn net_collections_in_period(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<i64> {
    let mut lines = Vec::new();
    load_ar_collection_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    load_patient_refund_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    let mut total = Metrics::default();
    for line in &lines {
        total.add(line.metrics);
    }
    Ok(total.net_collections_cents())
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let drill = request
        .drill
        .as_deref()
        .map(|token| Drill::parse(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;

    let cohort_mode = matches!(drill, Some(Drill::Cohort(_)))
        || (grouping == Grouping::Cohort && matches!(drill, None | Some(Drill::All)));
    if cohort_mode {
        let procedures = load_cohort_procedures(
            db,
            &practice_id,
            &period,
            request.office_id.as_deref(),
            held,
        )?;
        return match &drill {
            Some(drill) => build_cohort_drill(db, request, &period, &procedures, drill),
            None => build_cohort_summary(db, request, &period, &procedures),
        };
    }

    let lines = load_period_lines(
        db,
        &practice_id,
        &period,
        request.office_id.as_deref(),
        held,
    )?;
    match &drill {
        Some(drill) => build_period_drill(db, request, &period, &lines, drill),
        None => build_period_summary(db, request, &period, grouping, &lines),
    }
}

fn group_entry_for(
    db: &Db,
    grouping: Grouping,
    line: &PeriodLine,
) -> rusqlite::Result<(String, String, Option<String>, String)> {
    match grouping {
        Grouping::Month => {
            let ym = year_month(line.occurred_on);
            Ok((ym.clone(), ym.clone(), None, format!("month:{ym}")))
        }
        Grouping::Provider => Ok((
            line.provider_id.clone(),
            provider_label(db, &line.provider_id)?,
            None,
            format!("provider:{}", line.provider_id),
        )),
        Grouping::Office => Ok((
            line.office_id.clone(),
            office_label(db, &line.office_id)?,
            None,
            format!("office:{}", line.office_id),
        )),
        Grouping::OfficeProvider => Ok((
            format!("{}:{}", line.office_id, line.provider_id),
            office_label(db, &line.office_id)?,
            Some(provider_label(db, &line.provider_id)?),
            format!("office_provider:{}:{}", line.office_id, line.provider_id),
        )),
        Grouping::Payer => Ok((
            line.payer_id.clone(),
            payer_label(db, &line.payer_id)?,
            None,
            format!("payer:{}", line.payer_id),
        )),
        Grouping::Cohort => {
            let ym = year_month(line.occurred_on);
            Ok((ym.clone(), ym.clone(), None, format!("cohort:{ym}")))
        }
    }
}

fn build_period_summary(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    grouping: Grouping,
    lines: &[PeriodLine],
) -> Result<Report, ReportError> {
    let mut grouped: BTreeMap<String, (String, Option<String>, String, Metrics)> = BTreeMap::new();
    for line in lines {
        let (key, primary, secondary, token) = group_entry_for(db, grouping, line)?;
        grouped
            .entry(key)
            .or_insert_with(|| (primary, secondary, token, Metrics::default()))
            .3
            .add(line.metrics);
    }

    let mut sorted: Vec<(String, String, Option<String>, String, Metrics)> = grouped
        .into_iter()
        .map(|(k, (a, b, token, metrics))| (k, a, b, token, metrics))
        .collect();
    sorted.sort_by(|left, right| (&left.1, &left.2, &left.0).cmp(&(&right.1, &right.2, &right.0)));

    let mut total = Metrics::default();
    let mut rows = Vec::with_capacity(sorted.len());
    for (key, primary, secondary, token, metrics) in sorted {
        total.add(metrics);
        let mut cells = vec![Cell::Text(primary)];
        if let Some(sec) = secondary {
            cells.push(Cell::Text(sec));
        }
        cells.extend(metrics.cells()?);
        rows.push(Row {
            key,
            cells,
            drill: Some(token),
            patient_id: None,
        });
    }

    let (mut columns, mut totals) = summary_leading_columns(grouping);
    columns.extend(metric_columns(false));
    totals.extend(total.cells()?);

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(false),
        drilled: false,
    })
}

fn build_period_drill(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    lines: &[PeriodLine],
    drill: &Drill,
) -> Result<Report, ReportError> {
    let mut matched: Vec<&PeriodLine> = lines
        .iter()
        .filter(|line| drill.matches_period(line))
        .collect();
    matched.sort_by(|left, right| {
        left.occurred_on
            .cmp(&right.occurred_on)
            .then_with(|| left.key.cmp(&right.key))
    });

    let mut total = Metrics::default();
    let mut rows = Vec::with_capacity(matched.len());
    for line in matched {
        total.add(line.metrics);
        let patient_cell = match &line.patient_id {
            Some(id) => Cell::Text(patient_name(db, id)?),
            None => Cell::Empty,
        };
        let mut cells = vec![
            Cell::Text(date_text(line.occurred_on)),
            patient_cell,
            Cell::Text(office_label(db, &line.office_id)?),
            Cell::Text(provider_label(db, &line.provider_id)?),
            Cell::Text(payer_label(db, &line.payer_id)?),
            Cell::Text(line.kind.to_string()),
        ];
        cells.extend(line.metrics.cells()?);
        rows.push(Row {
            key: line.key.clone(),
            cells,
            drill: None,
            patient_id: line.patient_id.clone(),
        });
    }

    let mut columns = vec![
        date_column("date", "Date"),
        phi_text_column("patient", "Patient"),
        text_column("office", "Location"),
        text_column("provider", "Provider"),
        text_column("payer", "Payer"),
        text_column("kind", "Kind"),
    ];
    columns.extend(metric_columns(false));
    let mut totals = vec![Cell::Empty; 6];
    totals.extend(total.cells()?);

    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title(db)?),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: None,
        definitions: definitions(false),
        drilled: true,
    })
}

fn build_cohort_summary(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    procedures: &[CohortProcedure],
) -> Result<Report, ReportError> {
    let mut grouped: BTreeMap<String, Metrics> = BTreeMap::new();
    for proc in procedures {
        grouped
            .entry(year_month(proc.service_date))
            .or_default()
            .add(proc.metrics);
    }

    let mut total = Metrics::default();
    let mut rows = Vec::with_capacity(grouped.len());
    for (ym, metrics) in grouped {
        total.add(metrics);
        let mut cells = vec![Cell::Text(ym.clone())];
        cells.extend(metrics.cells()?);
        rows.push(Row {
            key: ym.clone(),
            cells,
            drill: Some(format!("cohort:{ym}")),
            patient_id: None,
        });
    }

    let (mut columns, mut totals) = summary_leading_columns(Grouping::Cohort);
    columns.extend(metric_columns(true));
    totals.extend(total.cells()?);

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: Some(ALL_KEY.to_string()),
        definitions: definitions(true),
        drilled: false,
    })
}

fn build_cohort_drill(
    db: &Db,
    request: &ReportRequest,
    period: &Period,
    procedures: &[CohortProcedure],
    drill: &Drill,
) -> Result<Report, ReportError> {
    let mut matched: Vec<&CohortProcedure> = procedures
        .iter()
        .filter(|proc| match drill {
            Drill::All => true,
            Drill::Cohort(ym) => year_month(proc.service_date) == *ym,
            _ => false,
        })
        .collect();
    matched.sort_by(|left, right| {
        left.service_date
            .cmp(&right.service_date)
            .then_with(|| left.procedure_id.cmp(&right.procedure_id))
    });

    let mut total = Metrics::default();
    let mut rows = Vec::with_capacity(matched.len());
    for proc in matched {
        total.add(proc.metrics);
        let mut cells = vec![
            Cell::Text(date_text(proc.service_date)),
            Cell::Text(patient_name(db, &proc.patient_id)?),
            Cell::Text(proc.code.clone()),
            Cell::Text(office_label(db, &proc.office_id)?),
            Cell::Text(provider_label(db, &proc.provider_id)?),
            Cell::Text(payer_label(db, &proc.payer_id)?),
        ];
        cells.extend(proc.metrics.cells()?);
        rows.push(Row {
            key: format!("proc:{}", proc.procedure_id),
            cells,
            drill: None,
            patient_id: Some(proc.patient_id.clone()),
        });
    }

    let mut columns = vec![
        date_column("date", "Service date"),
        phi_text_column("patient", "Patient"),
        text_column("code", "Code"),
        text_column("office", "Location"),
        text_column("provider", "Provider"),
        text_column("payer", "Payer"),
    ];
    columns.extend(metric_columns(true));
    let mut totals = vec![Cell::Empty; 6];
    totals.extend(total.cells()?);

    Ok(Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, drill.title(db)?),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals: Some(totals),
        totals_drill: None,
        definitions: definitions(true),
        drilled: true,
    })
}

fn summary_leading_columns(grouping: Grouping) -> (Vec<Column>, Vec<Cell>) {
    match grouping {
        Grouping::Month => (vec![text_column("month", "Month")], vec![Cell::Empty]),
        Grouping::Provider => (vec![text_column("provider", "Provider")], vec![Cell::Empty]),
        Grouping::Office => (vec![text_column("office", "Location")], vec![Cell::Empty]),
        Grouping::OfficeProvider => (
            vec![
                text_column("office", "Location"),
                text_column("provider", "Provider"),
            ],
            vec![Cell::Empty, Cell::Empty],
        ),
        Grouping::Payer => (vec![text_column("payer", "Payer")], vec![Cell::Empty]),
        Grouping::Cohort => (
            vec![text_column("cohort", "Service month")],
            vec![Cell::Empty],
        ),
    }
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

fn metric_columns(cohort: bool) -> [Column; 10] {
    if cohort {
        return [
            money_column(
                "gross_production",
                "Gross production",
                "fees charged to date for procedures serviced in the cohort month",
            ),
            money_column(
                "contractual_write_offs",
                "Contractual write-offs",
                "all-time contractual write-offs tied to those procedures",
            ),
            money_column(
                "discounts_adjustments",
                "Discounts & adjustments",
                "all-time discounts and adjustments tied to those procedures",
            ),
            money_column(
                "net_production",
                "Net production",
                "gross production less contractual write-offs and discounts for the cohort",
            ),
            money_column(
                "patient_receipts",
                "Patient receipts",
                "standing patient allocations tied to those procedures to date",
            ),
            money_column(
                "insurance_receipts",
                "Insurance receipts",
                "standing insurer allocations tied to those procedures to date",
            ),
            money_column(
                "refunds_recoupments",
                "Refunds & recoupments",
                "carrier recoupments tied to those procedures to date",
            ),
            money_column(
                "net_collections",
                "Net collections",
                "to-date patient and insurance receipts less recoupments for the cohort",
            ),
            money_column(
                "cash_receipts",
                "Cash receipts (in period)",
                "standing receipts received within the selected period for those cohort procedures",
            ),
            percent_column(
                "collection_rate",
                "Collection rate",
                "to-date net collections divided by to-date net production for the service cohort",
            ),
        ];
    }
    [
        money_column(
            "gross_production",
            "Gross production",
            "fees charged for completed procedures, by entry date, with reversals netted in",
        ),
        money_column(
            "contractual_write_offs",
            "Contractual write-offs",
            "contractual write-offs posted in the period, attributed to originating service location and provider",
        ),
        money_column(
            "discounts_adjustments",
            "Discounts & adjustments",
            "discounts and patient adjustments posted in the period, attributed to originating service location and provider",
        ),
        money_column(
            "net_production",
            "Net production",
            "gross production less contractual write-offs and discounts",
        ),
        money_column(
            "patient_receipts",
            "Patient receipts",
            "allocated patient payments and applied credits in the period, net of unapplies and receipt reversals",
        ),
        money_column(
            "insurance_receipts",
            "Insurance receipts",
            "allocated insurer payments and applied held payments in the period, net of unposts",
        ),
        money_column(
            "refunds_recoupments",
            "Refunds & recoupments",
            "patient refunds (pro-rata across originating allocations) and carrier recoupments posted in the period",
        ),
        money_column(
            "net_collections",
            "Net collections",
            "patient receipts plus insurance receipts less refunds and recoupments",
        ),
        money_column(
            "cash_receipts",
            "Cash receipts (in period)",
            "cash, card, check, and EFT receipts entering undeposited funds or bank in the period, net of receipt reversals",
        ),
        percent_column(
            "collection_rate",
            "Collection rate",
            "net collections divided by net production, rounded half up",
        ),
    ]
}

fn definitions(cohort: bool) -> Vec<Definition> {
    let mut list = vec![
        Definition {
            term: "Gross production".to_string(),
            text: "Fees charged for completed procedures on the production account, with reversals netted in. Ties to the Production report's Gross column.".to_string(),
        },
        Definition {
            term: "Contractual write-offs".to_string(),
            text: "Net debits on the contractual write-off account. Together with Discounts & adjustments, ties to the Production report's Adjustments column.".to_string(),
        },
        Definition {
            term: "Discounts & adjustments".to_string(),
            text: "Net debits on the discount account (membership discounts and patient adjustments).".to_string(),
        },
        Definition {
            term: "Net production".to_string(),
            text: "Gross production less Contractual write-offs and Discounts & adjustments. Ties to the Production report's Net column.".to_string(),
        },
        Definition {
            term: "Patient receipts".to_string(),
            text: "Allocated patient receipts and applied patient credits crediting accounts receivable, net of unapplied allocations and reversed patient receipts.".to_string(),
        },
        Definition {
            term: "Insurance receipts".to_string(),
            text: "Allocated carrier receipts and applied held carrier payments crediting accounts receivable, net of un-posted carrier payments.".to_string(),
        },
        Definition {
            term: "Refunds & recoupments".to_string(),
            text: "Patient refunds (attributed pro-rata across the receipt's originating allocations) and carrier recoupments. Ties to the Provider collections report's Refunds column.".to_string(),
        },
        Definition {
            term: "Net collections".to_string(),
            text: "Patient receipts plus Insurance receipts less Refunds & recoupments.".to_string(),
        },
        Definition {
            term: "Cash receipts (in period)".to_string(),
            text: "Gross patient and carrier receipts entering undeposited funds or bank during the selected period (including unapplied prepayments and held carrier funds, excluding prior credits applied in the period), net of receipt reversals.".to_string(),
        },
        Definition {
            term: "Collection rate".to_string(),
            text: "Net collections divided by Net production, rounded half up to basis points (displayed to one decimal place). Blank when Net production is zero or negative.".to_string(),
        },
        Definition {
            term: "Attribution".to_string(),
            text: "Location and provider are attributed from the originating procedure first, falling back to the journal line. Payer grouping attributes procedure activity to the claim's carrier (or the patient's active primary carrier on the service date when unbilled) and to Self-pay otherwise.".to_string(),
        },
    ];
    if cohort {
        list.push(Definition {
            term: "Service cohort".to_string(),
            text: "Groups procedures by their service month within the selected period and sums all to-date charges, write-offs, discounts, standing allocations, and recoupments tied to those procedures. Distinguishes true collection leakage from prior-AR recovery when monthly collection rates exceed 100%.".to_string(),
        });
    }
    list
}

fn keep_office(office_id: &str, held: &BTreeSet<String>, office_filter: Option<&str>) -> bool {
    held.contains(office_id) && office_filter.is_none_or(|wanted| wanted == office_id)
}

fn load_period_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<Vec<PeriodLine>> {
    let mut lines = Vec::new();
    load_production_and_adjustment_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    load_ar_collection_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    load_patient_refund_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    load_cash_receipt_lines(db, practice_id, period, office_filter, held, &mut lines)?;
    Ok(lines)
}

fn load_production_and_adjustment_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<PeriodLine>,
) -> rusqlite::Result<()> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                account.role, \
                COALESCE(proc.office_id, line.office_id), \
                COALESCE(proc.provider_id, line.provider_id), \
                line.procedure_id, \
                line.claim_id, \
                COALESCE(proc_chart.patient_id, line_chart.patient_id), \
                line.credit_cents - line.debit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         LEFT JOIN chart proc_chart ON proc_chart.id = proc.chart_id \
         LEFT JOIN chart line_chart ON line_chart.id = line.chart_id \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role IN ('production', 'contractual_write_off', 'discount') \
         ORDER BY line.id",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, i64>(8)?,
            ))
        },
    )?;
    for row in rows {
        let (
            line_id,
            occurred_on,
            role,
            office_id,
            provider_opt,
            procedure_id,
            claim_id,
            patient_id,
            net_credit,
        ) = row?;
        if !keep_office(&office_id, held, office_filter) {
            continue;
        }
        let payer_id = payer_for_line(db, claim_id.as_deref(), procedure_id.as_deref())?;
        let (kind, metrics) = match role.as_str() {
            "production" => (
                "Charge",
                Metrics {
                    gross_production_cents: net_credit,
                    ..Metrics::default()
                },
            ),
            "contractual_write_off" => (
                "Contractual write-off",
                Metrics {
                    contractual_write_offs_cents: -net_credit,
                    ..Metrics::default()
                },
            ),
            _ => (
                "Discount / adjustment",
                Metrics {
                    discounts_adjustments_cents: -net_credit,
                    ..Metrics::default()
                },
            ),
        };
        out.push(PeriodLine {
            key: format!("prod:{line_id}"),
            occurred_on,
            office_id,
            provider_id: provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string()),
            payer_id,
            patient_id,
            kind,
            metrics,
        });
    }
    Ok(())
}

fn load_ar_collection_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<PeriodLine>,
) -> rusqlite::Result<()> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                cmd.operation, \
                orig_cmd.operation, \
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
                OR (entry.reverses_id IS NOT NULL AND orig_cmd.operation = 'post_receipt')) \
         ORDER BY line.id",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, i64>(9)?,
            ))
        },
    )?;
    for row in rows {
        let (
            line_id,
            occurred_on,
            op,
            orig_op,
            office_id,
            provider_opt,
            procedure_id,
            claim_id,
            patient_id,
            net_credit,
        ) = row?;
        if !keep_office(&office_id, held, office_filter) {
            continue;
        }
        let payer_id = payer_for_line(db, claim_id.as_deref(), procedure_id.as_deref())?;
        let effective = orig_op.as_deref().unwrap_or(op.as_str());
        let (kind, metrics) = classify_ar_collection_line(effective, net_credit);
        out.push(PeriodLine {
            key: format!("coll:{line_id}"),
            occurred_on,
            office_id,
            provider_id: provider_opt.unwrap_or_else(|| NO_PROVIDER.to_string()),
            payer_id,
            patient_id,
            kind,
            metrics,
        });
    }
    Ok(())
}

fn classify_ar_collection_line(effective_op: &str, net_credit: i64) -> (&'static str, Metrics) {
    match effective_op {
        "post_recoupment" => (
            "Recoupment",
            Metrics {
                refunds_recoupments_cents: -net_credit,
                ..Metrics::default()
            },
        ),
        "post_insurance_receipt" | "apply_carrier_payment" | "unpost_carrier_payment" => (
            "Insurance receipt",
            Metrics {
                insurance_receipts_cents: net_credit,
                ..Metrics::default()
            },
        ),
        _ => (
            "Patient receipt",
            Metrics {
                patient_receipts_cents: net_credit,
                ..Metrics::default()
            },
        ),
    }
}

fn load_patient_refund_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<PeriodLine>,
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
        let origins = refund_origins(
            db,
            &receipt_id,
            amount_cents,
            &receipt_office_id,
            payer_person_id.as_deref(),
            occurred_on,
        )?;
        for (office_id, provider_id, payer_id, share_cents) in origins {
            if !keep_office(&office_id, held, office_filter) {
                continue;
            }
            out.push(PeriodLine {
                key: format!("refund:{refund_id}:{office_id}:{provider_id}:{payer_id}"),
                occurred_on,
                office_id,
                provider_id,
                payer_id,
                patient_id: patient_id.clone(),
                kind: "Refund",
                metrics: Metrics {
                    refunds_recoupments_cents: share_cents,
                    ..Metrics::default()
                },
            });
        }
    }
    Ok(())
}

fn load_cash_receipt_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<PeriodLine>,
) -> rusqlite::Result<()> {
    let mut stmt = db.conn().prepare(
        "SELECT line.id, \
                entry.occurred_on, \
                r.id, \
                r.command_id, \
                r.office_id, \
                r.payer_kind, \
                r.payer_carrier_id, \
                (SELECT pat.id FROM patient pat WHERE pat.person_id = r.payer_person_id ORDER BY pat.id LIMIT 1), \
                line.debit_cents - line.credit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN command cmd ON cmd.id = entry.command_id \
         LEFT JOIN journal_entry orig ON orig.id = entry.reverses_id \
         LEFT JOIN command orig_cmd ON orig_cmd.id = orig.command_id \
         JOIN account ON account.id = line.account_id \
         JOIN receipt r ON r.command_id = COALESCE(orig.command_id, entry.command_id) \
         WHERE entry.practice_id = ?1 \
           AND entry.occurred_on >= ?2 AND entry.occurred_on <= ?3 \
           AND account.practice_id = entry.practice_id \
           AND account.role IN ('undeposited_funds', 'bank') \
           AND (cmd.operation IN ('post_receipt', 'post_insurance_receipt') \
                OR (entry.reverses_id IS NOT NULL AND orig_cmd.operation = 'post_receipt')) \
         ORDER BY line.id",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, i64>(8)?,
            ))
        },
    )?;
    for row in rows {
        let (
            line_id,
            occurred_on,
            receipt_id,
            receipt_cmd_id,
            receipt_office_id,
            payer_kind,
            payer_carrier_id,
            payer_patient_id,
            net_cash,
        ) = row?;
        emit_cash_receipt_slices(
            db,
            CashReceiptRow {
                line_id,
                occurred_on,
                receipt_id,
                receipt_cmd_id,
                receipt_office_id,
                payer_kind,
                payer_carrier_id,
                payer_patient_id,
                net_cash,
            },
            office_filter,
            held,
            out,
        )?;
    }
    Ok(())
}

struct CashReceiptRow {
    line_id: i64,
    occurred_on: NaiveDate,
    receipt_id: String,
    receipt_cmd_id: String,
    receipt_office_id: String,
    payer_kind: String,
    payer_carrier_id: Option<String>,
    payer_patient_id: Option<String>,
    net_cash: i64,
}

fn emit_cash_receipt_slices(
    db: &Db,
    row: CashReceiptRow,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
    out: &mut Vec<PeriodLine>,
) -> rusqlite::Result<()> {
    let sign = if row.net_cash < 0 { -1 } else { 1 };
    let abs_cash = row.net_cash.abs();
    let allocs = receipt_initial_allocations(db, &row.receipt_id, &row.receipt_cmd_id)?;
    let mut allocated_sum = 0i64;
    for (idx, alloc) in allocs.into_iter().enumerate() {
        allocated_sum += alloc.amount_cents;
        if !keep_office(&alloc.office_id, held, office_filter) {
            continue;
        }
        let payer_id = if row.payer_kind == "carrier" {
            row.payer_carrier_id
                .clone()
                .unwrap_or_else(|| SELF_PAY_KEY.to_string())
        } else {
            payer_for_line(db, None, Some(&alloc.procedure_id))?
        };
        out.push(PeriodLine {
            key: format!("cash:{}:a{idx}", row.line_id),
            occurred_on: row.occurred_on,
            office_id: alloc.office_id,
            provider_id: alloc.provider_id,
            payer_id,
            patient_id: Some(alloc.patient_id),
            kind: "Cash receipt",
            metrics: Metrics {
                cash_receipts_cents: sign * alloc.amount_cents,
                ..Metrics::default()
            },
        });
    }
    let remainder = abs_cash - allocated_sum;
    if remainder > 0 && keep_office(&row.receipt_office_id, held, office_filter) {
        let payer_id = row
            .payer_carrier_id
            .unwrap_or_else(|| SELF_PAY_KEY.to_string());
        out.push(PeriodLine {
            key: format!("cash:{}:rem", row.line_id),
            occurred_on: row.occurred_on,
            office_id: row.receipt_office_id,
            provider_id: NO_PROVIDER.to_string(),
            payer_id,
            patient_id: row.payer_patient_id,
            kind: "Cash receipt",
            metrics: Metrics {
                cash_receipts_cents: sign * remainder,
                ..Metrics::default()
            },
        });
    }
    Ok(())
}

struct ReceiptAllocation {
    procedure_id: String,
    office_id: String,
    provider_id: String,
    patient_id: String,
    amount_cents: i64,
}

fn receipt_initial_allocations(
    db: &Db,
    receipt_id: &str,
    receipt_cmd_id: &str,
) -> rusqlite::Result<Vec<ReceiptAllocation>> {
    let mut stmt = db.conn().prepare(
        "SELECT proc.id, proc.office_id, proc.provider_id, ch.patient_id, alloc.amount_cents \
         FROM allocation alloc \
         JOIN procedure proc ON proc.id = alloc.procedure_id \
         JOIN chart ch ON ch.id = proc.chart_id \
         WHERE alloc.receipt_id = ?1 AND alloc.command_id = ?2 \
         ORDER BY alloc.id",
    )?;
    let rows = stmt.query_map(params![receipt_id, receipt_cmd_id], |row| {
        Ok(ReceiptAllocation {
            procedure_id: row.get(0)?,
            office_id: row.get(1)?,
            provider_id: row.get(2)?,
            patient_id: row.get(3)?,
            amount_cents: row.get(4)?,
        })
    })?;
    rows.collect()
}

fn load_cohort_procedures(
    db: &Db,
    practice_id: &str,
    period: &Period,
    office_filter: Option<&str>,
    held: &BTreeSet<String>,
) -> rusqlite::Result<Vec<CohortProcedure>> {
    let mut stmt = db.conn().prepare(
        "SELECT proc.id, proc.service_date, code.code, proc.office_id, proc.provider_id, ch.patient_id \
         FROM procedure proc \
         JOIN office o ON o.id = proc.office_id \
         JOIN chart ch ON ch.id = proc.chart_id \
         JOIN procedurecode code ON code.id = proc.procedure_code_id \
         WHERE o.practice_id = ?1 \
           AND proc.service_date >= ?2 AND proc.service_date <= ?3 \
           AND EXISTS (SELECT 1 FROM journal_line jl WHERE jl.procedure_id = proc.id) \
         ORDER BY proc.service_date, proc.id",
    )?;
    let rows = stmt.query_map(
        params![practice_id, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    for row in rows {
        let (procedure_id, service_date, code, office_id, provider_id, patient_id) = row?;
        if !keep_office(&office_id, held, office_filter) {
            continue;
        }
        let metrics = cohort_metrics_for_procedure(db, &procedure_id, period)?;
        if metrics.is_zero() {
            continue;
        }
        let payer_id = payer_for_line(db, None, Some(&procedure_id))?;
        out.push(CohortProcedure {
            procedure_id,
            service_date,
            code,
            office_id,
            provider_id,
            payer_id,
            patient_id,
            metrics,
        });
    }
    Ok(out)
}

fn cohort_metrics_for_procedure(
    db: &Db,
    procedure_id: &str,
    period: &Period,
) -> rusqlite::Result<Metrics> {
    let (gross, write_offs, discounts): (i64, i64, i64) = db.conn().query_row(
        "SELECT COALESCE(SUM(CASE WHEN a.role = 'production' \
                                  THEN jl.credit_cents - jl.debit_cents ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN a.role = 'contractual_write_off' \
                                  THEN jl.debit_cents - jl.credit_cents ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN a.role = 'discount' \
                                  THEN jl.debit_cents - jl.credit_cents ELSE 0 END), 0) \
         FROM journal_line jl \
         JOIN account a ON a.id = jl.account_id \
         WHERE jl.procedure_id = ?1 \
           AND a.role IN ('production', 'contractual_write_off', 'discount')",
        [procedure_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let (patient_rec, ins_rec, period_cash): (i64, i64, i64) = db.conn().query_row(
        "SELECT COALESCE(SUM(CASE WHEN r.payer_kind = 'person' \
                                  THEN alloc.amount_cents ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN r.payer_kind = 'carrier' \
                                  THEN alloc.amount_cents ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN r_entry.occurred_on >= ?2 AND r_entry.occurred_on <= ?3 \
                                  THEN alloc.amount_cents ELSE 0 END), 0) \
         FROM allocation alloc \
         JOIN receipt r ON r.id = alloc.receipt_id \
         JOIN journal_entry r_entry ON r_entry.command_id = r.command_id \
         WHERE alloc.procedure_id = ?1 \
           AND alloc.reversed_by_command_id IS NULL \
           AND r_entry.state = ?4",
        params![
            procedure_id,
            SqlDate(period.from),
            SqlDate(period.to),
            EntryState::Standing.as_str(),
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let recoupments: i64 = db.conn().query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM recoupment WHERE procedure_id = ?1",
        [procedure_id],
        |row| row.get(0),
    )?;
    Ok(Metrics {
        gross_production_cents: gross,
        contractual_write_offs_cents: write_offs,
        discounts_adjustments_cents: discounts,
        patient_receipts_cents: patient_rec,
        insurance_receipts_cents: ins_rec,
        refunds_recoupments_cents: recoupments,
        cash_receipts_cents: period_cash,
    })
}

fn allocation_totals_by_origin(
    db: &Db,
    receipt_id: &str,
    standing_only: bool,
) -> rusqlite::Result<BTreeMap<(String, String), BTreeMap<String, i64>>> {
    let filter = if standing_only {
        "alloc.reversed_by_command_id IS NULL"
    } else {
        "alloc.reversed_by_command_id IS NOT NULL"
    };
    let sql = format!(
        "SELECT proc.office_id, proc.provider_id, proc.id, alloc.amount_cents \
         FROM allocation alloc \
         JOIN procedure proc ON proc.id = alloc.procedure_id \
         WHERE alloc.receipt_id = ?1 AND {filter} \
         ORDER BY alloc.id"
    );
    let mut stmt = db.conn().prepare(&sql)?;
    let rows = stmt.query_map([receipt_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    let mut totals: BTreeMap<(String, String), BTreeMap<String, i64>> = BTreeMap::new();
    for row in rows {
        let (office_id, provider_id, proc_id, cents) = row?;
        let payer_id = payer_for_line(db, None, Some(&proc_id))?;
        *totals
            .entry((office_id, provider_id))
            .or_default()
            .entry(payer_id)
            .or_default() += cents;
    }
    Ok(totals)
}

fn split_pro_rata_keys<K: Clone + Ord>(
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

fn split_refund_across_origins(
    amount_cents: i64,
    by_office_provider: &BTreeMap<(String, String), BTreeMap<String, i64>>,
) -> Vec<(String, String, String, i64)> {
    let op_totals: BTreeMap<(String, String), i64> = by_office_provider
        .iter()
        .map(|(key, payers)| (key.clone(), payers.values().copied().sum()))
        .collect();
    if op_totals.values().copied().sum::<i64>() <= 0 {
        return Vec::new();
    }
    let mut slices = Vec::new();
    for ((office_id, provider_id), op_share) in split_pro_rata_keys(amount_cents, &op_totals) {
        let Some(payers) = by_office_provider.get(&(office_id.clone(), provider_id.clone())) else {
            continue;
        };
        for (payer_id, payer_share) in split_pro_rata_keys(op_share, payers) {
            slices.push((
                office_id.clone(),
                provider_id.clone(),
                payer_id,
                payer_share,
            ));
        }
    }
    slices
}

fn refund_fallback_origin(
    db: &Db,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: NaiveDate,
) -> rusqlite::Result<(String, String, String)> {
    let Some(person_id) = payer_person_id else {
        return Ok((
            receipt_office_id.to_string(),
            NO_PROVIDER.to_string(),
            SELF_PAY_KEY.to_string(),
        ));
    };
    let from_payer: Option<(String, String, String)> = db
        .conn()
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
        .optional()?;
    match from_payer {
        Some((office_id, provider_id, proc_id)) => {
            let payer_id = payer_for_line(db, None, Some(&proc_id))?;
            Ok((office_id, provider_id, payer_id))
        }
        None => Ok((
            receipt_office_id.to_string(),
            NO_PROVIDER.to_string(),
            SELF_PAY_KEY.to_string(),
        )),
    }
}

fn refund_origins(
    db: &Db,
    receipt_id: &str,
    amount_cents: i64,
    receipt_office_id: &str,
    payer_person_id: Option<&str>,
    occurred_on: NaiveDate,
) -> rusqlite::Result<Vec<(String, String, String, i64)>> {
    let mut by_office_provider = allocation_totals_by_origin(db, receipt_id, true)?;
    if by_office_provider.is_empty() {
        by_office_provider = allocation_totals_by_origin(db, receipt_id, false)?;
    }
    let slices = split_refund_across_origins(amount_cents, &by_office_provider);
    if !slices.is_empty() {
        return Ok(slices);
    }
    let (office_id, provider_id, payer_id) =
        refund_fallback_origin(db, receipt_office_id, payer_person_id, occurred_on)?;
    Ok(vec![(office_id, provider_id, payer_id, amount_cents)])
}

fn payer_for_line(
    db: &Db,
    claim_id: Option<&str>,
    procedure_id: Option<&str>,
) -> rusqlite::Result<String> {
    if let Some(cid) = claim_id {
        let carrier: Option<String> = db
            .conn()
            .query_row("SELECT carrier_id FROM claim WHERE id = ?1", [cid], |row| {
                row.get(0)
            })
            .optional()?;
        if let Some(carrier_id) = carrier {
            return Ok(carrier_id);
        }
    }
    let Some(pid) = procedure_id else {
        return Ok(SELF_PAY_KEY.to_string());
    };
    let from_claim: Option<String> = db
        .conn()
        .query_row(
            "SELECT c.carrier_id \
             FROM claim_line cl \
             JOIN claim c ON c.id = cl.claim_id \
             WHERE cl.procedure_id = ?1 AND c.status <> ?2 \
             ORDER BY (c.follows_claim_id IS NOT NULL), c.id \
             LIMIT 1",
            params![pid, ClaimState::Discarded.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(carrier_id) = from_claim {
        return Ok(carrier_id);
    }
    let from_coverage: Option<String> = db
        .conn()
        .query_row(
            "SELECT ip.carrier_id \
             FROM procedure p \
             JOIN coverage cov ON cov.chart_id = p.chart_id \
             JOIN insurance_plan ip ON ip.id = cov.insurance_plan_id \
             WHERE p.id = ?1 \
               AND cov.effective_from <= p.service_date \
               AND (cov.effective_to IS NULL OR cov.effective_to > p.service_date) \
             ORDER BY CASE cov.ordinal WHEN 'primary' THEN 0 WHEN 'secondary' THEN 1 ELSE 2 END, cov.id \
             LIMIT 1",
            [pid],
            |row| row.get(0),
        )
        .optional()?;
    Ok(from_coverage.unwrap_or_else(|| SELF_PAY_KEY.to_string()))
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

fn payer_label(db: &Db, payer_id: &str) -> rusqlite::Result<String> {
    if payer_id == SELF_PAY_KEY {
        return Ok(SELF_PAY_LABEL.to_string());
    }
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM carrier WHERE id = ?1",
            [payer_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| payer_id.to_string()))
}

fn patient_name(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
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

fn text_column(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi: false,
    }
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

fn money_column(key: &str, label: &str, basis: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Money,
        basis: Some(basis.to_string()),
        phi: false,
    }
}

fn percent_column(key: &str, label: &str, basis: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Percent,
        basis: Some(basis.to_string()),
        phi: false,
    }
}
