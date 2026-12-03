use std::collections::{BTreeMap, BTreeSet};

use chrono::Datelike;
use rusqlite::OptionalExtension;

use crate::commands::Reader;
use crate::dates::parse_date;
use crate::db::Db;
use crate::local_time;
use crate::permissions::{self, Permission};

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::{
    DISCOUNT_LINES, LineSelection, PRODUCTION_LINES, ReportScope, SelectedLine, WRITE_OFF_LINES,
    lines_at, selected_lines,
};

const NAME: &str = "production";
const NO_PROVIDER: &str = "none";
const NO_PROCEDURE: &str = "none";
const NO_PROVIDER_LABEL: &str = "No provider";
const GROSS_BASIS: &str = "fees";
const ADJUSTMENT_BASIS: &str = "write-offs and discounts posted in the period";
const NET_BASIS: &str = "gross less adjustments";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'p',
    title: "Production",
    group: ReportGroup::Production,
    permission: Permission::ReportOwnProduction,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("procedure"),
    group_by: &[
        GroupByOption {
            value: "provider",
            label: "By provider",
        },
        GroupByOption {
            value: "month",
            label: "By month",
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
            value: "consolidated",
            label: "Consolidated",
        },
    ],
    run,
};

#[derive(Clone, Copy)]
enum Side {
    Gross,
    Adjustment,
}

const SIDES: [(&LineSelection, Side); 3] = [
    (&PRODUCTION_LINES, Side::Gross),
    (&WRITE_OFF_LINES, Side::Adjustment),
    (&DISCOUNT_LINES, Side::Adjustment),
];

struct Figure {
    line: SelectedLine,
    gross_cents: i64,
    adjustment_cents: i64,
}

impl Figure {
    fn provider_key(&self) -> &str {
        self.line.provider_id.as_deref().unwrap_or(NO_PROVIDER)
    }

    fn month_key(&self) -> String {
        format!(
            "{}-{:02}",
            self.line.occurred_on.year(),
            self.line.occurred_on.month()
        )
    }
}

fn figures(
    db: &Db,
    scope: &ReportScope,
    period: &Period,
    held: &BTreeSet<String>,
) -> rusqlite::Result<Vec<Figure>> {
    let mut figures = Vec::new();
    for (selection, side) in SIDES {
        let lines = lines_at(
            selected_lines(db, scope, Some(period.from), selection)?,
            held,
        );
        figures.extend(lines.into_iter().map(|line| {
            let cents = line.amount_cents;
            let (gross_cents, adjustment_cents) = match side {
                Side::Gross => (cents, 0),
                Side::Adjustment => (0, cents),
            };
            Figure {
                line,
                gross_cents,
                adjustment_cents,
            }
        }));
    }
    Ok(figures)
}

fn sums(figures: &[&Figure]) -> [i64; 3] {
    let gross: i64 = figures.iter().map(|figure| figure.gross_cents).sum();
    let adjustments: i64 = figures.iter().map(|figure| figure.adjustment_cents).sum();
    [gross, adjustments, gross - adjustments]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderProductionSummary {
    pub provider_id: Option<String>,
    pub provider_name: String,
    pub gross_cents: i64,
    pub adjustment_cents: i64,
    pub net_cents: i64,
}

pub(crate) fn summary_for_offices(
    db: &Db,
    practice_id: &str,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
    held_offices: &BTreeSet<String>,
) -> rusqlite::Result<Vec<ProviderProductionSummary>> {
    let scope = ReportScope {
        practice_id,
        as_of: to,
        office_id: None,
    };
    let period = Period {
        from,
        to,
        label: String::new(),
    };
    let all = figures(db, &scope, &period, held_offices)?;
    let mut grouped: BTreeMap<String, Vec<&Figure>> = BTreeMap::new();
    for figure in &all {
        grouped
            .entry(figure.provider_key().to_string())
            .or_default()
            .push(figure);
    }
    let mut rows = Vec::with_capacity(grouped.len());
    for (key, group) in grouped {
        let [gross_cents, adjustment_cents, net_cents] = sums(&group);
        let provider_name = provider_label(db, &key)?;
        rows.push(ProviderProductionSummary {
            provider_id: (key != NO_PROVIDER).then_some(key),
            provider_name,
            gross_cents,
            adjustment_cents,
            net_cents,
        });
    }
    rows.sort_by(|left, right| left.provider_name.cmp(&right.provider_name));
    Ok(rows)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Provider,
    Month,
    Office,
    OfficeProvider,
    Consolidated,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Grouping, ReportError> {
        match text {
            None | Some("provider") => Ok(Grouping::Provider),
            Some("month") => Ok(Grouping::Month),
            Some("office") => Ok(Grouping::Office),
            Some("office_provider") => Ok(Grouping::OfficeProvider),
            Some("consolidated") => Ok(Grouping::Consolidated),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn column(self) -> Column {
        let (key, label) = match self {
            Grouping::Provider => ("provider", "Provider"),
            Grouping::Month => ("month", "Month"),
            Grouping::Office => ("office", "Location"),
            Grouping::OfficeProvider => ("office_provider", "Location · Provider"),
            Grouping::Consolidated => ("scope", "Scope"),
        };
        text_column(key, label, false)
    }

    fn key_of(self, figure: &Figure) -> String {
        match self {
            Grouping::Provider => figure.provider_key().to_string(),
            Grouping::Month => figure.month_key(),
            Grouping::Office => figure.line.office_id.clone(),
            Grouping::OfficeProvider => {
                format!("{}:{}", figure.line.office_id, figure.provider_key())
            }
            Grouping::Consolidated => "all".to_string(),
        }
    }

    fn token(self, key: &str) -> String {
        match self {
            Grouping::Provider => format!("provider:{key}"),
            Grouping::Month => format!("month:{key}"),
            Grouping::Office => format!("office:{key}"),
            Grouping::OfficeProvider => format!("office_provider:{key}"),
            Grouping::Consolidated => "all".to_string(),
        }
    }

    fn label(self, db: &Db, key: &str) -> rusqlite::Result<String> {
        match self {
            Grouping::Provider => provider_label(db, key),
            Grouping::Month => Ok(key.to_string()),
            Grouping::Office => office_label(db, key),
            Grouping::OfficeProvider => {
                let (office_id, provider_id) = key.split_once(':').unwrap_or((key, NO_PROVIDER));
                Ok(format!(
                    "{} · {}",
                    office_label(db, office_id)?,
                    provider_label(db, provider_id)?
                ))
            }
            Grouping::Consolidated => Ok("All locations (consolidated)".to_string()),
        }
    }
}

enum Token {
    All,
    Provider(String),
    Month(String),
    Office(String),
    OfficeProvider(String, String),
}

impl Token {
    fn parse(text: &str) -> Option<Token> {
        if text == "all" {
            return Some(Token::All);
        }
        let (kind, value) = text.split_once(':')?;
        match kind {
            "provider" if !value.is_empty() => Some(Token::Provider(value.to_string())),
            "month" if parse_date(&format!("{value}-01")).is_some() => {
                Some(Token::Month(value.to_string()))
            }
            "office" if !value.is_empty() => Some(Token::Office(value.to_string())),
            "office_provider" => {
                let (office_id, provider_id) = value.split_once(':')?;
                (!office_id.is_empty() && !provider_id.is_empty())
                    .then(|| Token::OfficeProvider(office_id.to_string(), provider_id.to_string()))
            }
            _ => None,
        }
    }

    fn selects(&self, figure: &Figure) -> bool {
        match self {
            Token::All => true,
            Token::Provider(key) => figure.provider_key() == key,
            Token::Month(key) => figure.month_key() == *key,
            Token::Office(office_id) => figure.line.office_id == *office_id,
            Token::OfficeProvider(office_id, provider_id) => {
                figure.line.office_id == *office_id && figure.provider_key() == provider_id
            }
        }
    }

    fn title(&self, db: &Db) -> rusqlite::Result<Option<String>> {
        match self {
            Token::All => Ok(None),
            Token::Provider(key) => provider_label(db, key).map(Some),
            Token::Month(key) => Ok(Some(key.clone())),
            Token::Office(office_id) => office_label(db, office_id).map(Some),
            Token::OfficeProvider(office_id, provider_id) => Ok(Some(format!(
                "{} · {}",
                office_label(db, office_id)?,
                provider_label(db, provider_id)?
            ))),
        }
    }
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

fn provider_exists(db: &Db, key: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
        [key],
        |row| row.get(0),
    )
}

fn provider_label(db: &Db, key: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row("SELECT name FROM provider WHERE id = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(name.unwrap_or_else(|| NO_PROVIDER_LABEL.to_string()))
}

fn text_column(key: &str, label: &str, phi: bool) -> Column {
    column(key, label, ColumnKind::Text, None, phi)
}

fn money_column(key: &str, label: &str, basis: &str) -> Column {
    column(key, label, ColumnKind::Money, Some(basis), false)
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn money_columns(gross: &str, adjustments: &str, net: &str) -> Vec<Column> {
    vec![
        money_column("gross", gross, GROSS_BASIS),
        money_column("adjustments", adjustments, ADJUSTMENT_BASIS),
        money_column("net", net, NET_BASIS),
    ]
}

fn money_cells(sums: [i64; 3]) -> impl Iterator<Item = Cell> {
    sums.into_iter().map(Cell::Number)
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Gross production",
            "Fees charged for completed procedures, by the date the charge was posted, with reversals netted in.",
        ),
        (
            "Adjustments",
            "Contractual write-offs and discounts, by the date each was posted. A write-off posted in November for an October procedure is a November adjustment.",
        ),
        ("Net production", "Gross production less adjustments."),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn linked_provider(db: &Db, user_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM provider WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()
}

fn visible_to_reader(
    figures: Vec<Figure>,
    full_offices: &BTreeSet<String>,
    own_provider: Option<&str>,
) -> Vec<Figure> {
    figures
        .into_iter()
        .filter(|figure| {
            full_offices.contains(&figure.line.office_id)
                || own_provider
                    .is_some_and(|provider| figure.line.provider_id.as_deref() == Some(provider))
        })
        .collect()
}

fn run(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let token = request
        .drill
        .as_deref()
        .map(|text| Token::parse(text).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    if let Some(Token::Provider(key)) = &token
        && key != NO_PROVIDER
        && !provider_exists(db, key)?
    {
        return Err(ReportError::Invalid("drill"));
    }
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: period.to,
        office_id: request.office_id.as_deref(),
    };
    let full_offices =
        permissions::offices_permitting(db, reader.user_id, Permission::ReportProduction)?;
    let own_provider = linked_provider(db, reader.user_id)?;
    let figures = visible_to_reader(
        figures(db, &scope, &period, held)?,
        &full_offices,
        own_provider.as_deref(),
    );
    let mut report = envelope(db, request, period);
    match &token {
        Some(token) => drill(db, &mut report, token, &figures)?,
        None => summary(db, &mut report, grouping, &figures)?,
    }
    Ok(report)
}

fn envelope(db: &Db, request: &ReportRequest, period: Period) -> Report {
    Report {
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
        columns: Vec::new(),
        rows: Vec::new(),
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    }
}

fn transfer_metrics(db: &Db, group: &[&Figure]) -> rusqlite::Result<(i64, i64)> {
    let mut transfer_patients = BTreeSet::new();
    let mut transfer_net_cents = 0i64;
    for figure in group {
        let Some(procedure_id) = figure.line.procedure_id.as_deref() else {
            continue;
        };
        let row: Option<(String, String)> = db
            .conn()
            .query_row(
                "SELECT patient.id, patient.home_office_id \
                 FROM procedure \
                 JOIN chart ON chart.id = procedure.chart_id \
                 JOIN patient ON patient.id = chart.patient_id \
                 WHERE procedure.id = ?1",
                [procedure_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((patient_id, home_office_id)) = row
            && home_office_id != figure.line.office_id
        {
            transfer_patients.insert(patient_id);
            transfer_net_cents += figure.gross_cents - figure.adjustment_cents;
        }
    }
    Ok((transfer_patients.len() as i64, transfer_net_cents))
}

fn summary(
    db: &Db,
    report: &mut Report,
    grouping: Grouping,
    figures: &[Figure],
) -> rusqlite::Result<()> {
    let show_transfers = matches!(grouping, Grouping::Office | Grouping::Consolidated);
    let mut groups: BTreeMap<String, Vec<&Figure>> = BTreeMap::new();
    for figure in figures {
        groups
            .entry(grouping.key_of(figure))
            .or_default()
            .push(figure);
    }
    let mut rows = Vec::new();
    for (key, group) in groups {
        let label = grouping.label(db, &key)?;
        let mut cells: Vec<Cell> = std::iter::once(Cell::Text(label.clone()))
            .chain(money_cells(sums(&group)))
            .collect();
        if show_transfers {
            let (patients, net_cents) = transfer_metrics(db, &group)?;
            cells.push(Cell::Number(patients));
            cells.push(Cell::Number(net_cents));
        }
        let row = Row {
            drill: Some(grouping.token(&key)),
            key,
            cells,
            patient_id: None,
        };
        rows.push((label, row));
    }
    rows.sort_by(|(left, left_row), (right, right_row)| {
        (left, &left_row.key).cmp(&(right, &right_row.key))
    });
    let all: Vec<&Figure> = figures.iter().collect();
    let mut cols: Vec<Column> = std::iter::once(grouping.column())
        .chain(money_columns("Gross", "Adjustments", "Net"))
        .collect();
    let mut totals: Vec<Cell> = std::iter::once(Cell::Empty)
        .chain(money_cells(sums(&all)))
        .collect();
    if show_transfers {
        cols.push(column(
            "transfer_patients",
            "Transfer patients",
            ColumnKind::Count,
            Some("distinct patients whose home location differs from service location"),
            false,
        ));
        cols.push(money_column(
            "transfer_net",
            "Transfer net",
            "net production from inter-location visits (subset of Net, never double-counted)",
        ));
        let (all_patients, all_transfer_net) = transfer_metrics(db, &all)?;
        totals.push(Cell::Number(all_patients));
        totals.push(Cell::Number(all_transfer_net));
        report.definitions.push(Definition {
            term: "Inter-location transfers".to_string(),
            text: "Patients treated at a location other than their home location. Transfer net is an informational subset of Net and is never double-counted in consolidated totals.".to_string(),
        });
    }
    report.columns = cols;
    report.rows = rows.into_iter().map(|(_, row)| row).collect();
    report.totals = Some(totals);
    report.totals_drill = Some("all".to_string());
    Ok(())
}

struct ProcedureDetail {
    patient_id: String,
    patient: String,
    service_date: String,
    code: String,
    tooth: Option<String>,
}

fn procedure_detail(db: &Db, procedure_id: &str) -> rusqlite::Result<ProcedureDetail> {
    db.conn().query_row(
        "SELECT chart.patient_id, person.last_name || ', ' || person.first_name, \
                procedure.service_date, code.code, \
                (SELECT target.tooth FROM anatomical_target target \
                 WHERE target.procedure_id = procedure.id ORDER BY target.id LIMIT 1) \
         FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN procedurecode code ON code.id = procedure.procedure_code_id \
         WHERE procedure.id = ?1",
        [procedure_id],
        |row| {
            Ok(ProcedureDetail {
                patient_id: row.get(0)?,
                patient: row.get(1)?,
                service_date: row.get(2)?,
                code: row.get(3)?,
                tooth: row.get(4)?,
            })
        },
    )
}

fn drill(db: &Db, report: &mut Report, token: &Token, figures: &[Figure]) -> rusqlite::Result<()> {
    let selected: Vec<&Figure> = figures
        .iter()
        .filter(|figure| token.selects(figure))
        .collect();
    let mut by_procedure: BTreeMap<Option<&str>, Vec<&Figure>> = BTreeMap::new();
    for figure in &selected {
        by_procedure
            .entry(figure.line.procedure_id.as_deref())
            .or_default()
            .push(figure);
    }
    let mut rows = Vec::new();
    for (procedure_id, group) in by_procedure {
        let detail = procedure_id
            .map(|id| procedure_detail(db, id))
            .transpose()?;
        let text = |value: Option<String>| value.map_or(Cell::Empty, Cell::Text);
        let cells = [
            text(detail.as_ref().map(|detail| detail.patient.clone())),
            text(detail.as_ref().map(|detail| detail.service_date.clone())),
            text(detail.as_ref().map(|detail| detail.code.clone())),
            text(detail.as_ref().and_then(|detail| detail.tooth.clone())),
        ]
        .into_iter()
        .chain(money_cells(sums(&group)))
        .collect();
        let key = procedure_id.unwrap_or(NO_PROCEDURE).to_string();
        let order = detail.as_ref().map(|detail| {
            (
                detail.service_date.clone(),
                detail.patient.clone(),
                key.clone(),
            )
        });
        rows.push((
            order,
            Row {
                key,
                cells,
                drill: None,
                patient_id: detail.map(|detail| detail.patient_id),
            },
        ));
    }
    rows.sort_by(|(left, _), (right, _)| left.cmp(right));
    if let Some(title) = token.title(db)? {
        report.title = format!("{} · {title}", DEF.title);
    }
    report.drilled = true;
    report.definitions.extend([
        Definition {
            term: "Service date".to_string(),
            text: "The date the procedure was performed.".to_string(),
        },
        Definition {
            term: "Amounts".to_string(),
            text: "The entries posted in the period, which may be later than the service date."
                .to_string(),
        },
    ]);
    report.columns = vec![
        text_column("patient", "Patient", true),
        column("date", "Service date", ColumnKind::Date, None, false),
        text_column("code", "Code", false),
        text_column("tooth", "Tooth", false),
    ];
    report
        .columns
        .extend(money_columns("Fee", "Adjustment", "Net"));
    report.rows = rows.into_iter().map(|(_, row)| row).collect();
    report.totals = Some(
        std::iter::repeat_n(Cell::Empty, 4)
            .chain(money_cells(sums(&selected)))
            .collect(),
    );
    Ok(())
}
