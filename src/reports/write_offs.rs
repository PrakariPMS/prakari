use std::collections::{BTreeMap, BTreeSet};

use rusqlite::OptionalExtension;

use crate::commands::Reader;
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::{ReportScope, WRITE_OFF_LINES, lines_at, selected_lines};

const NAME: &str = "write_offs";
const NO_KEY: &str = "none";
const NO_CLAIM: &str = "No claim";
const NO_CODE: &str = "No code";
const NO_PROVIDER: &str = "No provider";
const UCR_BASIS: &str = "the practice fee charged for those procedures";
const CONTRACTED_BASIS: &str = "UCR fee less the write-offs in the period";
const WRITE_OFF_BASIS: &str = "contractual write-offs posted in the period";
const SHARE_BASIS: &str = "write-off over UCR fee";
const SHARE_SCALE: i128 = 10_000;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'w',
    title: "PPO write-offs",
    group: ReportGroup::Insurance,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[
        GroupByOption {
            value: "insurer",
            label: "By payer",
        },
        GroupByOption {
            value: "code",
            label: "By code",
        },
        GroupByOption {
            value: "provider",
            label: "By provider",
        },
    ],
    run,
};

#[derive(Clone, Copy)]
enum Grouping {
    Insurer,
    Code,
    Provider,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Grouping, ReportError> {
        match text {
            None | Some("insurer") => Ok(Grouping::Insurer),
            Some("code") => Ok(Grouping::Code),
            Some("provider") => Ok(Grouping::Provider),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn column(self) -> (&'static str, &'static str) {
        match self {
            Grouping::Insurer => ("payer", "Payer"),
            Grouping::Code => ("code", "Code"),
            Grouping::Provider => ("provider", "Provider"),
        }
    }
}

struct ProcedureNet {
    net_cents: i64,
    fee_cents: i64,
}

struct Bucket {
    label: String,
    write_off_cents: i64,
    procedures: BTreeMap<String, ProcedureNet>,
}

struct Built {
    key: String,
    label: String,
    procedures: i64,
    ucr_cents: i64,
    write_off_cents: i64,
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: period.to,
        office_id: request.office_id.as_deref(),
    };
    let lines = lines_at(
        selected_lines(db, &scope, Some(period.from), &WRITE_OFF_LINES)?,
        held,
    );
    let built = rows_of(db, grouping, &lines)?;
    envelope(db, request, period, grouping, &built)
}

fn rows_of(
    db: &Db,
    grouping: Grouping,
    lines: &[super::SelectedLine],
) -> Result<Vec<Built>, rusqlite::Error> {
    let mut buckets: BTreeMap<String, Bucket> = BTreeMap::new();
    for line in lines {
        let (key, label) = group_of(db, grouping, line)?;
        let bucket = buckets.entry(key).or_insert_with(|| Bucket {
            label,
            write_off_cents: 0,
            procedures: BTreeMap::new(),
        });
        bucket.write_off_cents += line.amount_cents;
        if let Some(procedure_id) = &line.procedure_id {
            let fee_cents = procedure_fee(db, procedure_id)?;
            let procedure = bucket
                .procedures
                .entry(procedure_id.clone())
                .or_insert(ProcedureNet {
                    net_cents: 0,
                    fee_cents,
                });
            procedure.net_cents += line.amount_cents;
        }
    }
    let mut built = Vec::new();
    for (key, bucket) in buckets {
        let counted: Vec<&ProcedureNet> = bucket
            .procedures
            .values()
            .filter(|procedure| procedure.net_cents != 0)
            .collect();
        let procedures = counted.len() as i64;
        if procedures == 0 && bucket.write_off_cents == 0 {
            continue;
        }
        let ucr_cents = counted.iter().map(|procedure| procedure.fee_cents).sum();
        built.push(Built {
            key,
            label: bucket.label,
            procedures,
            ucr_cents,
            write_off_cents: bucket.write_off_cents,
        });
    }
    built.sort_by(|left, right| {
        right
            .write_off_cents
            .cmp(&left.write_off_cents)
            .then_with(|| left.label.cmp(&right.label))
            .then_with(|| left.key.cmp(&right.key))
    });
    Ok(built)
}

fn group_of(
    db: &Db,
    grouping: Grouping,
    line: &super::SelectedLine,
) -> Result<(String, String), rusqlite::Error> {
    match grouping {
        Grouping::Insurer => payer_of(db, line.claim_id.as_deref()),
        Grouping::Code => code_of(db, line.procedure_id.as_deref()),
        Grouping::Provider => provider_of(db, line.provider_id.as_deref()),
    }
}

fn payer_of(db: &Db, claim_id: Option<&str>) -> Result<(String, String), rusqlite::Error> {
    let Some(claim_id) = claim_id else {
        return Ok((NO_KEY.to_string(), NO_CLAIM.to_string()));
    };
    let found: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT carrier.id, carrier.name FROM claim \
             JOIN carrier ON carrier.id = claim.carrier_id \
             WHERE claim.id = ?1",
            [claim_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| (NO_KEY.to_string(), NO_CLAIM.to_string())))
}

fn code_of(db: &Db, procedure_id: Option<&str>) -> Result<(String, String), rusqlite::Error> {
    let Some(procedure_id) = procedure_id else {
        return Ok((NO_KEY.to_string(), NO_CODE.to_string()));
    };
    let code: Option<String> = db
        .conn()
        .query_row(
            "SELECT code.code FROM procedure \
             JOIN procedurecode code ON code.id = procedure.procedure_code_id \
             WHERE procedure.id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match code {
        Some(code) => (code.clone(), code),
        None => (NO_KEY.to_string(), NO_CODE.to_string()),
    })
}

fn procedure_fee(db: &Db, procedure_id: &str) -> Result<i64, rusqlite::Error> {
    let fee: Option<i64> = db
        .conn()
        .query_row(
            "SELECT COALESCE(fee_cents, 0) FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(fee.unwrap_or(0))
}

fn provider_of(db: &Db, provider_id: Option<&str>) -> Result<(String, String), rusqlite::Error> {
    let Some(provider_id) = provider_id else {
        return Ok((NO_KEY.to_string(), NO_PROVIDER.to_string()));
    };
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok((
        provider_id.to_string(),
        name.unwrap_or_else(|| NO_PROVIDER.to_string()),
    ))
}

fn envelope(
    db: &Db,
    request: &ReportRequest,
    period: Period,
    grouping: Grouping,
    built: &[Built],
) -> Result<Report, ReportError> {
    let rows = built
        .iter()
        .map(|row| {
            Ok(Row {
                key: row.key.clone(),
                cells: figure_cells(row)?,
                drill: None,
                patient_id: None,
            })
        })
        .collect::<Result<Vec<_>, ReportError>>()?;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns: columns(grouping),
        rows,
        totals: Some(total_cells(built)?),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}

fn applied_filters(request: &ReportRequest) -> Vec<AppliedFilter> {
    let Some(value) = &request.group_by else {
        return Vec::new();
    };
    let label = DEF
        .group_by
        .iter()
        .find(|option| option.value == value)
        .map(|option| option.label)
        .unwrap_or(value.as_str());
    vec![AppliedFilter {
        name: Filter::GroupBy.name().to_string(),
        value: value.clone(),
        label: label.to_string(),
    }]
}

fn columns(grouping: Grouping) -> Vec<Column> {
    let (key, label) = grouping.column();
    vec![
        column(key, label, ColumnKind::Text, None),
        column("procedures", "Procedures", ColumnKind::Count, None),
        column("ucr", "UCR fee", ColumnKind::Money, Some(UCR_BASIS)),
        column(
            "contracted",
            "Contracted",
            ColumnKind::Money,
            Some(CONTRACTED_BASIS),
        ),
        column(
            "write_off",
            "Write-off",
            ColumnKind::Money,
            Some(WRITE_OFF_BASIS),
        ),
        column(
            "share",
            "Write-off share",
            ColumnKind::Percent,
            Some(SHARE_BASIS),
        ),
    ]
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi: false,
    }
}

fn figure_cells(row: &Built) -> Result<Vec<Cell>, ReportError> {
    Ok(vec![
        Cell::Text(row.label.clone()),
        Cell::Number(row.procedures),
        Cell::Number(row.ucr_cents),
        Cell::Number(row.ucr_cents - row.write_off_cents),
        Cell::Number(row.write_off_cents),
        share_basis_points(row.write_off_cents, row.ucr_cents)?,
    ])
}

fn total_cells(rows: &[Built]) -> Result<Vec<Cell>, ReportError> {
    let procedures = rows.iter().map(|row| row.procedures).sum();
    let ucr_cents = rows.iter().map(|row| row.ucr_cents).sum();
    let write_off_cents = rows.iter().map(|row| row.write_off_cents).sum();
    Ok(vec![
        Cell::Empty,
        Cell::Number(procedures),
        Cell::Number(ucr_cents),
        Cell::Number(ucr_cents - write_off_cents),
        Cell::Number(write_off_cents),
        share_basis_points(write_off_cents, ucr_cents)?,
    ])
}

fn share_basis_points(write_off_cents: i64, ucr_cents: i64) -> Result<Cell, ReportError> {
    if ucr_cents == 0 {
        return Ok(Cell::Empty);
    }
    let write_off = i128::from(write_off_cents);
    let ucr = i128::from(ucr_cents);
    let scaled = write_off
        .checked_mul(SHARE_SCALE)
        .ok_or(ReportError::Invalid("share"))?;
    let quotient = scaled.div_euclid(ucr);
    let remainder = scaled.rem_euclid(ucr);
    let rounded = if remainder * 2 >= ucr.abs() {
        quotient
            .checked_add(1)
            .ok_or(ReportError::Invalid("share"))?
    } else {
        quotient
    };
    i64::try_from(rounded)
        .map(Cell::Number)
        .map_err(|_| ReportError::Invalid("share"))
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Write-off",
            "By entry date: a write-off posted in November for an October crown is a November write-off; reversals net in.",
        ),
        ("UCR fee", "The practice fee charged for those procedures."),
        ("Contracted", "UCR fee less the write-offs in the period."),
        (
            "Write-off share",
            "The largest shares are the contracts to renegotiate first.",
        ),
        (
            "Total",
            "Equals the net movement of the contractual write-off account in the period at the offices you may see.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}
