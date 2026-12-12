use std::collections::BTreeSet;

use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime};
use serde::Serialize;
use ts_rs::TS;

use crate::commands::{CommandError, Reader};
use crate::dates::month_day_text;
use crate::db::Db;
use crate::local_time::{self, ZoneError};
use crate::permissions::Permission;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ReportColumnKindPayload")]
pub enum ColumnKind {
    Text,
    Date,
    Money,
    Count,
    Percent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub key: String,
    pub label: String,
    pub kind: ColumnKind,
    pub basis: Option<String>,
    pub phi: bool,
}

impl Column {
    pub fn new(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Self {
        Self {
            key: key.to_string(),
            label: label.to_string(),
            kind,
            basis: basis.map(str::to_string),
            phi,
        }
    }

    pub fn text(key: &str, label: &str) -> Self {
        Self::new(key, label, ColumnKind::Text, None, false)
    }

    pub fn phi_text(key: &str, label: &str) -> Self {
        Self::new(key, label, ColumnKind::Text, None, true)
    }

    pub fn date(key: &str, label: &str) -> Self {
        Self::new(key, label, ColumnKind::Date, None, false)
    }

    pub fn count(key: &str, label: &str, basis: Option<&str>) -> Self {
        Self::new(key, label, ColumnKind::Count, basis, false)
    }

    pub fn money(key: &str, label: &str, basis: &str) -> Self {
        Self::new(key, label, ColumnKind::Money, Some(basis), false)
    }

    pub fn percent(key: &str, label: &str, basis: &str) -> Self {
        Self::new(key, label, ColumnKind::Percent, Some(basis), false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub cells: Vec<Cell>,
    pub drill: Option<String>,
    pub patient_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub label: String,
}

impl Period {
    /// Equal-length contiguous prior period ending the day before `self.from`.
    pub fn prior_period(&self) -> Option<Self> {
        let span_days = (self.to - self.from).num_days();
        if span_days < 0 {
            return None;
        }
        let prior_to = self.from.pred_opt()?;
        let prior_from = prior_to.checked_sub_days(Days::new(span_days as u64))?;
        Some(Self {
            from: prior_from,
            to: prior_to,
            label: period_label(prior_from, prior_to),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedFilter {
    pub name: String,
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub term: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub name: String,
    pub title: String,
    pub generated_at: NaiveDateTime,
    pub period: Option<Period>,
    pub office_id: Option<String>,
    pub filters: Vec<AppliedFilter>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub totals: Option<Vec<Cell>>,
    pub totals_drill: Option<String>,
    pub definitions: Vec<Definition>,
    pub drilled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodName {
    ThisMonth,
    LastMonth,
    ThisQuarter,
    LastQuarter,
    ThisYear,
    LastYear,
    Trailing90Days,
    Last6Months,
    Last12Months,
}

impl PeriodName {
    pub fn parse(text: &str) -> Option<PeriodName> {
        match text {
            "this_month" => Some(PeriodName::ThisMonth),
            "last_month" => Some(PeriodName::LastMonth),
            "this_quarter" => Some(PeriodName::ThisQuarter),
            "last_quarter" => Some(PeriodName::LastQuarter),
            "this_year" => Some(PeriodName::ThisYear),
            "last_year" => Some(PeriodName::LastYear),
            "trailing_90_days" => Some(PeriodName::Trailing90Days),
            "last_6_months" => Some(PeriodName::Last6Months),
            "last_12_months" => Some(PeriodName::Last12Months),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PeriodName::ThisMonth => "this_month",
            PeriodName::LastMonth => "last_month",
            PeriodName::ThisQuarter => "this_quarter",
            PeriodName::LastQuarter => "last_quarter",
            PeriodName::ThisYear => "this_year",
            PeriodName::LastYear => "last_year",
            PeriodName::Trailing90Days => "trailing_90_days",
            PeriodName::Last6Months => "last_6_months",
            PeriodName::Last12Months => "last_12_months",
        }
    }

    fn span(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        match self {
            PeriodName::Trailing90Days => {
                let from = today.checked_sub_days(Days::new(89))?;
                return Some((from, today));
            }
            PeriodName::Last6Months => {
                let this_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?;
                let from = this_month.checked_sub_months(Months::new(5))?;
                let to = this_month.checked_add_months(Months::new(1))?.pred_opt()?;
                return Some((from, to));
            }
            PeriodName::Last12Months => {
                let this_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?;
                let from = this_month.checked_sub_months(Months::new(11))?;
                let to = this_month.checked_add_months(Months::new(1))?.pred_opt()?;
                return Some((from, to));
            }
            _ => {}
        }
        let (months, back) = match self {
            PeriodName::ThisMonth => (1, 0),
            PeriodName::LastMonth => (1, 1),
            PeriodName::ThisQuarter => (3, 0),
            PeriodName::LastQuarter => (3, 1),
            PeriodName::ThisYear => (12, 0),
            PeriodName::LastYear => (12, 1),
            PeriodName::Trailing90Days | PeriodName::Last6Months | PeriodName::Last12Months => {
                unreachable!()
            }
        };
        let block_start = (today.month() - 1) / months * months + 1;
        let from = NaiveDate::from_ymd_opt(today.year(), block_start, 1)?
            .checked_sub_months(Months::new(back * months))?;
        let to = from.checked_add_months(Months::new(months))?.pred_opt()?;
        Some((from, to))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultPeriod {
    None,
    ThisMonth,
    LastMonth,
}

impl DefaultPeriod {
    pub fn name(self) -> Option<&'static str> {
        match self {
            DefaultPeriod::None => None,
            DefaultPeriod::ThisMonth => Some("this_month"),
            DefaultPeriod::LastMonth => Some("last_month"),
        }
    }

    fn period(self) -> Option<PeriodName> {
        self.name().and_then(PeriodName::parse)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Provider,
    Carrier,
    AppointmentType,
    Weekday,
    Patient,
    User,
    ProcedureCode,
    MinDays,
    GroupBy,
}

impl Filter {
    pub fn name(self) -> &'static str {
        match self {
            Filter::Provider => "provider_id",
            Filter::Carrier => "carrier_id",
            Filter::AppointmentType => "appointment_type_id",
            Filter::Weekday => "weekday",
            Filter::Patient => "patient_id",
            Filter::User => "user_id",
            Filter::ProcedureCode => "procedure_code_id",
            Filter::MinDays => "min_days",
            Filter::GroupBy => "group_by",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportGroup {
    Production,
    Money,
    Insurance,
    Schedule,
    Clinical,
    Worklist,
    Security,
}

impl ReportGroup {
    pub fn name(self) -> &'static str {
        match self {
            ReportGroup::Production => "production",
            ReportGroup::Money => "money",
            ReportGroup::Insurance => "insurance",
            ReportGroup::Schedule => "schedule",
            ReportGroup::Clinical => "clinical",
            ReportGroup::Worklist => "worklist",
            ReportGroup::Security => "security",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportRequest {
    pub period: Option<PeriodName>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub office_id: Option<String>,
    pub provider_id: Option<String>,
    pub carrier_id: Option<String>,
    pub appointment_type_id: Option<String>,
    pub weekday: Option<String>,
    pub patient_id: Option<String>,
    pub user_id: Option<String>,
    pub procedure_code_id: Option<String>,
    pub min_days: Option<u32>,
    pub group_by: Option<String>,
    pub drill: Option<String>,
}

impl ReportRequest {
    pub(super) fn filters_given(&self) -> Vec<Filter> {
        [
            (Filter::Provider, &self.provider_id),
            (Filter::Carrier, &self.carrier_id),
            (Filter::AppointmentType, &self.appointment_type_id),
            (Filter::Weekday, &self.weekday),
            (Filter::Patient, &self.patient_id),
            (Filter::User, &self.user_id),
            (Filter::ProcedureCode, &self.procedure_code_id),
            (Filter::GroupBy, &self.group_by),
        ]
        .into_iter()
        .filter(|(_, value)| value.is_some())
        .map(|(filter, _)| filter)
        .chain(self.min_days.map(|_| Filter::MinDays))
        .collect()
    }

    pub fn resolve_period(
        &self,
        db: &Db,
        default: DefaultPeriod,
    ) -> Result<Option<Period>, ReportError> {
        let explicit = match (self.from, self.to) {
            (Some(from), Some(to)) => Some((from, to)),
            (None, None) => None,
            (Some(_), None) => return Err(ReportError::MissingDate("to")),
            (None, Some(_)) => return Err(ReportError::MissingDate("from")),
        };
        let named = self.period.or(default.period());
        let (from, to) = match (explicit, named) {
            (Some(dates), _) => dates,
            (None, Some(name)) => name
                .span(self.office_today(db)?)
                .ok_or(ReportError::InvalidDate)?,
            (None, None) => return Ok(None),
        };
        if from > to {
            return Err(ReportError::InvalidDate);
        }
        Ok(Some(Period {
            from,
            to,
            label: period_label(from, to),
        }))
    }

    fn office_today(&self, db: &Db) -> Result<NaiveDate, ZoneError> {
        match self
            .office_id
            .as_deref()
            .map(|id| local_time::local_today(db, id))
        {
            Some(Err(ZoneError::UnknownOffice)) | None => local_time::the_practice_today(db),
            Some(today) => today,
        }
    }
}

fn period_label(from: NaiveDate, to: NaiveDate) -> String {
    if from.year() == to.year() {
        format!(
            "{} to {}, {}",
            month_day_text(from),
            month_day_text(to),
            to.year()
        )
    } else {
        format!(
            "{}, {} to {}, {}",
            month_day_text(from),
            from.year(),
            month_day_text(to),
            to.year()
        )
    }
}

#[derive(Debug)]
pub enum ReportError {
    NotFound,
    InvalidDate,
    Invalid(&'static str),
    MissingDate(&'static str),
    Command(CommandError),
}

impl From<CommandError> for ReportError {
    fn from(failure: CommandError) -> Self {
        ReportError::Command(failure)
    }
}

impl From<rusqlite::Error> for ReportError {
    fn from(failure: rusqlite::Error) -> Self {
        ReportError::Command(CommandError::Database(failure))
    }
}

impl From<ZoneError> for ReportError {
    fn from(failure: ZoneError) -> Self {
        ReportError::Command(failure.into())
    }
}

pub struct GroupByOption {
    pub value: &'static str,
    pub label: &'static str,
}

pub struct ReportDef {
    pub name: &'static str,
    pub key: char,
    pub title: &'static str,
    pub group: ReportGroup,
    pub permission: Permission,
    pub default_period: DefaultPeriod,
    pub filters: &'static [Filter],
    pub required_filters: &'static [Filter],
    pub row_audit_table: Option<&'static str>,
    pub group_by: &'static [GroupByOption],
    pub(super) run:
        fn(&Db, &Reader, &BTreeSet<String>, &ReportRequest) -> Result<Report, ReportError>,
}
