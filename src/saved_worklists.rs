use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::commands::{self, CommandError, CommandRequest, ReadOutcome, Reader};
use crate::dates::{instant_text, parse_date};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{self, Access, Permission};
use crate::reports::catalog::{self, CsvExport};
use crate::reports::model::{
    Cell, Column, ColumnKind, PeriodName, Report, ReportDef, ReportError, ReportRequest, Row,
};

const CREATE_SAVED_WORKLIST: &str = "create_saved_worklist";
const UPDATE_SAVED_WORKLIST: &str = "update_saved_worklist";
const RETIRE_SAVED_WORKLIST: &str = "retire_saved_worklist";
const LIST_SAVED_WORKLISTS: &str = "list_saved_worklists";
const RUN_SAVED_WORKLIST: &str = "run_saved_worklist";
const EXPORT_SAVED_WORKLIST_CSV: &str = "export_saved_worklist_csv";
const SAVED_WORKLIST_TABLE: &str = "saved_worklist";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDir {
    Asc,
    Desc,
}

impl SortDir {
    pub fn as_str(self) -> &'static str {
        match self {
            SortDir::Asc => "asc",
            SortDir::Desc => "desc",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "asc" => Some(SortDir::Asc),
            "desc" => Some(SortDir::Desc),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateOp {
    Eq,
    Contains,
    Gte,
    Lte,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnPredicate {
    pub column: String,
    pub op: PredicateOp,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedWorklistFilters {
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub carrier_id: Option<String>,
    #[serde(default)]
    pub appointment_type_id: Option<String>,
    #[serde(default)]
    pub weekday: Option<String>,
    #[serde(default)]
    pub patient_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub procedure_code_id: Option<String>,
    #[serde(default)]
    pub min_days: Option<u32>,
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub predicates: Vec<ColumnPredicate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWorklist {
    pub id: String,
    pub name: String,
    pub source_report: String,
    pub source_title: String,
    pub filters: SavedWorklistFilters,
    pub columns: Vec<String>,
    pub sort_column: Option<String>,
    pub sort_dir: SortDir,
    pub shared: bool,
    pub created_by: String,
    pub created_by_name: String,
    pub created_at: String,
    pub updated_at: String,
    pub retired: bool,
}

#[derive(Debug, Clone)]
pub struct NewSavedWorklist<'a> {
    pub name: &'a str,
    pub source_report: &'a str,
    pub filters: &'a SavedWorklistFilters,
    pub columns: &'a [String],
    pub sort_column: Option<&'a str>,
    pub sort_dir: SortDir,
    pub shared: bool,
}

#[derive(Debug, Clone)]
pub struct UpdateSavedWorklist<'a> {
    pub name: &'a str,
    pub filters: &'a SavedWorklistFilters,
    pub columns: &'a [String],
    pub sort_column: Option<&'a str>,
    pub sort_dir: SortDir,
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedWorklistRefusal {
    NotFound,
    BlankName,
    UnknownSourceReport(String),
    UnsupportedFilter(String),
    InvalidPeriod(String),
    InvalidDateRange,
    UnknownColumn(String),
    DuplicateColumn(String),
    InvalidPredicateValue(String),
    NotOwner,
    AlreadyRetired,
}

#[derive(Debug)]
pub enum SavedWorklistError {
    Refused(SavedWorklistRefusal),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for SavedWorklistError {
    fn from(failure: rusqlite::Error) -> Self {
        SavedWorklistError::Database(failure)
    }
}

impl From<SavedWorklistError> for CommandError {
    fn from(failure: SavedWorklistError) -> Self {
        match failure {
            SavedWorklistError::Database(inner) => CommandError::Database(inner),
            other => CommandError::SavedWorklist(other),
        }
    }
}

pub fn create_saved_worklist(
    db: &Db,
    request: &CommandRequest,
    input: &NewSavedWorklist,
) -> Result<SavedWorklist, CommandError> {
    let def = validate_source_and_permission_for_write(db, request.user_id, input.source_report)?;
    let trimmed_name = clean_name(input.name)?;
    let report_request = build_report_request(def, input.filters, None)?;
    let validated = validate_columns_and_predicates(
        db,
        request.user_id,
        def,
        &report_request,
        input.columns,
        input.sort_column,
        &input.filters.predicates,
    )?;

    let filters_json = serde_json::to_string(input.filters).map_err(|_| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::InvalidDateRange,
        ))
    })?;
    let columns_json = serde_json::to_string(&validated.columns).map_err(|_| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::InvalidDateRange,
        ))
    })?;

    let id = commands::run_refusable(
        db,
        CREATE_SAVED_WORKLIST,
        request,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        None,
        |db, command| {
            let practice_id = local_time::the_practice_id(db)
                .map_err(|_| SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))?;
            let worklist_id = new_ulid(db)?;
            let now = instant_text(db.clock().now().naive_utc());
            db.conn().execute(
                "INSERT INTO saved_worklist ( \
                   id, practice_id, name, source_report, filters_json, columns_json, \
                   sort_column, sort_dir, shared, created_by, created_at, updated_at, retired, command_id \
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, 0, ?12)",
                params![
                    worklist_id,
                    practice_id,
                    trimmed_name,
                    def.name,
                    filters_json,
                    columns_json,
                    validated.sort_column,
                    input.sort_dir.as_str(),
                    i64::from(input.shared),
                    command.user_id(),
                    now,
                    command.id(),
                ],
            )?;
            Ok::<String, SavedWorklistError>(worklist_id)
        },
    )?;

    load_worklist_by_id(db, &id)?.ok_or_else(|| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))
    })
}

pub fn update_saved_worklist(
    db: &Db,
    request: &CommandRequest,
    worklist_id: &str,
    input: &UpdateSavedWorklist,
) -> Result<SavedWorklist, CommandError> {
    let trimmed_name = clean_name(input.name)?;
    let id = commands::run_refusable(
        db,
        UPDATE_SAVED_WORKLIST,
        request,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        None,
        |db, command| {
            let existing = load_worklist_by_id(db, worklist_id)?
                .ok_or(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))?;
            if existing.retired {
                return Err(SavedWorklistError::Refused(
                    SavedWorklistRefusal::AlreadyRetired,
                ));
            }
            ensure_can_modify(db, command.user_id(), &existing)?;
            let def = catalog::find_report(&existing.source_report).ok_or_else(|| {
                SavedWorklistError::Refused(SavedWorklistRefusal::UnknownSourceReport(
                    existing.source_report.clone(),
                ))
            })?;
            ensure_source_permission_in_tx(db, command.user_id(), def)?;
            let report_request = build_report_request(def, input.filters, None)
                .map_err(refusal_from_command_error)?;
            let validated = validate_columns_and_predicates(
                db,
                command.user_id(),
                def,
                &report_request,
                input.columns,
                input.sort_column,
                &input.filters.predicates,
            )
            .map_err(refusal_from_command_error)?;
            let filters_json = serde_json::to_string(input.filters)
                .map_err(|_| SavedWorklistError::Refused(SavedWorklistRefusal::InvalidDateRange))?;
            let columns_json = serde_json::to_string(&validated.columns)
                .map_err(|_| SavedWorklistError::Refused(SavedWorklistRefusal::InvalidDateRange))?;
            let now = instant_text(db.clock().now().naive_utc());
            db.conn().execute(
                "UPDATE saved_worklist \
                 SET name = ?1, filters_json = ?2, columns_json = ?3, \
                     sort_column = ?4, sort_dir = ?5, shared = ?6, \
                     updated_at = ?7, command_id = ?8 \
                 WHERE id = ?9",
                params![
                    trimmed_name,
                    filters_json,
                    columns_json,
                    validated.sort_column,
                    input.sort_dir.as_str(),
                    i64::from(input.shared),
                    now,
                    command.id(),
                    existing.id,
                ],
            )?;
            Ok::<String, SavedWorklistError>(existing.id)
        },
    )?;

    load_worklist_by_id(db, &id)?.ok_or_else(|| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))
    })
}

pub fn retire_saved_worklist(
    db: &Db,
    request: &CommandRequest,
    worklist_id: &str,
) -> Result<SavedWorklist, CommandError> {
    let id = commands::run_refusable(
        db,
        RETIRE_SAVED_WORKLIST,
        request,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        None,
        |db, command| {
            let existing = load_worklist_by_id(db, worklist_id)?
                .ok_or(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))?;
            if existing.retired {
                return Err(SavedWorklistError::Refused(
                    SavedWorklistRefusal::AlreadyRetired,
                ));
            }
            ensure_can_modify(db, command.user_id(), &existing)?;
            let now = instant_text(db.clock().now().naive_utc());
            db.conn().execute(
                "UPDATE saved_worklist \
                 SET retired = 1, updated_at = ?1, command_id = ?2 \
                 WHERE id = ?3",
                params![now, command.id(), existing.id],
            )?;
            Ok::<String, SavedWorklistError>(existing.id)
        },
    )?;

    load_worklist_by_id(db, &id)?.ok_or_else(|| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))
    })
}

pub fn list_saved_worklists(db: &Db, reader: &Reader) -> Result<Vec<SavedWorklist>, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    require_schedule_view_read(
        db,
        reader,
        LIST_SAVED_WORKLISTS,
        "query",
        LIST_SAVED_WORKLISTS,
    )?;
    let held: Vec<Permission> = permissions::held_at_any_office(db, reader.user_id)?
        .into_iter()
        .collect();
    let all = load_visible_active_worklists(db, reader.user_id)?;
    let visible = all
        .into_iter()
        .filter(|item| {
            catalog::find_report(&item.source_report)
                .is_some_and(|def| permissions::satisfied_by(def.permission, &held))
        })
        .collect();
    commands::audit_read(
        db,
        reader.user_id,
        LIST_SAVED_WORKLISTS,
        "query",
        LIST_SAVED_WORKLISTS,
        None,
        ReadOutcome::Success,
    )?;
    Ok(visible)
}

pub enum PendingSavedWorklistRun {
    DeniedScheduleView {
        user_id: String,
        worklist_id: String,
    },
    DeniedSource {
        required: Permission,
        pending: catalog::PendingReport,
    },
    Ready(catalog::PendingReport),
}

impl PendingSavedWorklistRun {
    pub fn finish(self, db: &Db) -> Result<Report, CommandError> {
        match self {
            PendingSavedWorklistRun::DeniedScheduleView {
                user_id,
                worklist_id,
            } => {
                db.in_transaction(|db| {
                    commands::audit_read(
                        db,
                        &user_id,
                        RUN_SAVED_WORKLIST,
                        SAVED_WORKLIST_TABLE,
                        &worklist_id,
                        None,
                        ReadOutcome::Denied(Permission::ScheduleView),
                    )
                })?;
                Err(CommandError::Forbidden {
                    permission: Permission::ScheduleView,
                })
            }
            PendingSavedWorklistRun::DeniedSource { required, pending } => match pending.finish(db)
            {
                Err(ReportError::NotFound) | Ok(_) => Err(CommandError::Forbidden {
                    permission: required,
                }),
                Err(other) => Err(map_report_error(other)),
            },
            PendingSavedWorklistRun::Ready(shaped) => shaped.finish(db).map_err(map_report_error),
        }
    }
}

pub enum PendingSavedWorklistExport {
    DeniedScheduleView {
        user_id: String,
        worklist_id: String,
    },
    DeniedSource {
        required: Permission,
        pending: catalog::PendingCsvExport,
    },
    Ready(catalog::PendingCsvExport),
}

impl PendingSavedWorklistExport {
    pub fn finish(self, db: &Db) -> Result<CsvExport, CommandError> {
        match self {
            PendingSavedWorklistExport::DeniedScheduleView {
                user_id,
                worklist_id,
            } => {
                db.in_transaction(|db| {
                    commands::audit_read(
                        db,
                        &user_id,
                        EXPORT_SAVED_WORKLIST_CSV,
                        SAVED_WORKLIST_TABLE,
                        &worklist_id,
                        None,
                        ReadOutcome::Denied(Permission::ScheduleView),
                    )
                })?;
                Err(CommandError::Forbidden {
                    permission: Permission::ScheduleView,
                })
            }
            PendingSavedWorklistExport::DeniedSource { required, pending } => {
                match pending.finish(db) {
                    Err(ReportError::NotFound) | Ok(_) => Err(CommandError::Forbidden {
                        permission: required,
                    }),
                    Err(other) => Err(map_report_error(other)),
                }
            }
            PendingSavedWorklistExport::Ready(prepared) => {
                prepared.finish(db).map_err(map_report_error)
            }
        }
    }
}

pub fn read_saved_worklist_for_audit(
    db: &Db,
    reader: &Reader,
    worklist_id: &str,
    drill: Option<&str>,
) -> Result<PendingSavedWorklistRun, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    let held = permissions::held_at_any_office(db, reader.user_id)?;
    if !held.contains(&Permission::ScheduleView) {
        return Ok(PendingSavedWorklistRun::DeniedScheduleView {
            user_id: reader.user_id.to_string(),
            worklist_id: worklist_id.to_string(),
        });
    }
    let worklist = load_readable_worklist(db, reader.user_id, worklist_id)?;
    let def = catalog::find_report(&worklist.source_report).ok_or_else(|| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownSourceReport(worklist.source_report.clone()),
        ))
    })?;
    let report_request = build_report_request(def, &worklist.filters, drill)?;
    let pending = db
        .in_transaction(|db| catalog::read_for_audit(db, reader, def.name, &report_request))
        .map_err(map_report_error)?;
    if !pending.is_permitted() {
        let required = pending.required_permission();
        return Ok(PendingSavedWorklistRun::DeniedSource { required, pending });
    }
    let shaped = if drill.is_some() {
        pending.map_report(|mut report| {
            report.title = format!("{} · {}", worklist.name, report.title);
            report
        })
    } else {
        let wl = worklist.clone();
        pending.map_report(move |report| shape_report(report, &wl))
    };
    Ok(PendingSavedWorklistRun::Ready(shaped))
}

pub fn read_saved_worklist_csv_for_audit(
    db: &Db,
    reader: &Reader,
    worklist_id: &str,
    drill: Option<&str>,
) -> Result<PendingSavedWorklistExport, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    let held = permissions::held_at_any_office(db, reader.user_id)?;
    if !held.contains(&Permission::ScheduleView) {
        return Ok(PendingSavedWorklistExport::DeniedScheduleView {
            user_id: reader.user_id.to_string(),
            worklist_id: worklist_id.to_string(),
        });
    }
    let worklist = load_readable_worklist(db, reader.user_id, worklist_id)?;
    let def = catalog::find_report(&worklist.source_report).ok_or_else(|| {
        CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownSourceReport(worklist.source_report.clone()),
        ))
    })?;
    let report_request = build_report_request(def, &worklist.filters, drill)?;
    let pending = db
        .in_transaction(|db| catalog::read_for_audit(db, reader, def.name, &report_request))
        .map_err(map_report_error)?;
    if !pending.is_permitted() {
        let required = pending.required_permission();
        return Ok(PendingSavedWorklistExport::DeniedSource {
            required,
            pending: pending.prepare_export(),
        });
    }
    let shaped = if drill.is_some() {
        pending
    } else {
        let wl = worklist.clone();
        pending.map_report(move |report| shape_report(report, &wl))
    };
    Ok(PendingSavedWorklistExport::Ready(shaped.prepare_export()))
}

pub fn run_saved_worklist(
    db: &Db,
    reader: &Reader,
    worklist_id: &str,
    drill: Option<&str>,
) -> Result<Report, CommandError> {
    read_saved_worklist_for_audit(db, reader, worklist_id, drill)?.finish(db)
}

pub fn export_saved_worklist_csv(
    db: &Db,
    reader: &Reader,
    worklist_id: &str,
    drill: Option<&str>,
) -> Result<CsvExport, CommandError> {
    read_saved_worklist_csv_for_audit(db, reader, worklist_id, drill)?.finish(db)
}

pub(crate) fn load_readable_worklist(
    db: &Db,
    user_id: &str,
    worklist_id: &str,
) -> Result<SavedWorklist, CommandError> {
    let Some(worklist) = load_worklist_by_id(db, worklist_id)? else {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::NotFound,
        )));
    };
    if worklist.retired || (!worklist.shared && worklist.created_by != user_id) {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::NotFound,
        )));
    }
    Ok(worklist)
}

fn require_schedule_view_read(
    db: &Db,
    reader: &Reader,
    action: &str,
    target_table: &str,
    target_id: &str,
) -> Result<(), CommandError> {
    let held = permissions::held_at_any_office(db, reader.user_id)?;
    if !held.contains(&Permission::ScheduleView) {
        commands::audit_read(
            db,
            reader.user_id,
            action,
            target_table,
            target_id,
            None,
            ReadOutcome::Denied(Permission::ScheduleView),
        )?;
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleView,
        });
    }
    Ok(())
}

fn validate_source_and_permission_for_write(
    db: &Db,
    user_id: &str,
    source_report: &str,
) -> Result<&'static ReportDef, CommandError> {
    commands::sign_in(db, user_id)?;
    let held = permissions::held_at_any_office(db, user_id)?;
    if !held.contains(&Permission::ScheduleView) {
        commands::audit_read(
            db,
            user_id,
            CREATE_SAVED_WORKLIST,
            SAVED_WORKLIST_TABLE,
            CREATE_SAVED_WORKLIST,
            None,
            ReadOutcome::Denied(Permission::ScheduleView),
        )?;
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleView,
        });
    }
    let Some(def) = catalog::find_report(source_report.trim()) else {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownSourceReport(source_report.to_string()),
        )));
    };
    let held_vec: Vec<Permission> = held.into_iter().collect();
    if !permissions::satisfied_by(def.permission, &held_vec) {
        commands::audit_read(
            db,
            user_id,
            CREATE_SAVED_WORKLIST,
            SAVED_WORKLIST_TABLE,
            def.name,
            None,
            ReadOutcome::Denied(def.permission),
        )?;
        return Err(CommandError::Forbidden {
            permission: def.permission,
        });
    }
    Ok(def)
}

fn ensure_source_permission_in_tx(
    db: &Db,
    user_id: &str,
    def: &'static ReportDef,
) -> Result<(), SavedWorklistError> {
    let held: Vec<Permission> = permissions::held_at_any_office(db, user_id)?
        .into_iter()
        .collect();
    if !permissions::satisfied_by(def.permission, &held) {
        return Err(SavedWorklistError::Refused(SavedWorklistRefusal::NotOwner));
    }
    Ok(())
}

fn ensure_can_modify(
    db: &Db,
    user_id: &str,
    existing: &SavedWorklist,
) -> Result<(), SavedWorklistError> {
    if existing.created_by == user_id {
        return Ok(());
    }
    if existing.shared && permissions::permits_practice_wide(db, user_id, Permission::SetupOffice)?
    {
        return Ok(());
    }
    Err(SavedWorklistError::Refused(SavedWorklistRefusal::NotOwner))
}

fn clean_name(raw: &str) -> Result<String, CommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::BlankName,
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn build_report_request(
    def: &'static ReportDef,
    filters: &SavedWorklistFilters,
    drill: Option<&str>,
) -> Result<ReportRequest, CommandError> {
    let period = match filters
        .period
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(PeriodName::parse(raw).ok_or_else(|| {
            CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::InvalidPeriod(raw.to_string()),
            ))
        })?),
        None => None,
    };
    let from = match filters
        .from
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_date(raw).ok_or_else(|| {
            CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::InvalidDateRange,
            ))
        })?),
        None => None,
    };
    let to = match filters
        .to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_date(raw).ok_or_else(|| {
            CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::InvalidDateRange,
            ))
        })?),
        None => None,
    };
    if from.is_some() != to.is_some() {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::InvalidDateRange,
        )));
    }
    if let (Some(start), Some(end)) = (from, to)
        && start > end
    {
        return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::InvalidDateRange,
        )));
    }

    let request = ReportRequest {
        period,
        from,
        to,
        office_id: clean_opt(&filters.office_id),
        provider_id: clean_opt(&filters.provider_id),
        carrier_id: clean_opt(&filters.carrier_id),
        appointment_type_id: clean_opt(&filters.appointment_type_id),
        weekday: clean_opt(&filters.weekday),
        patient_id: clean_opt(&filters.patient_id),
        user_id: clean_opt(&filters.user_id),
        procedure_code_id: clean_opt(&filters.procedure_code_id),
        min_days: filters.min_days,
        group_by: clean_opt(&filters.group_by),
        drill: drill.map(str::to_string),
    };

    for (present, filter_name, filter_enum) in [
        (
            request.provider_id.is_some(),
            "provider_id",
            crate::reports::model::Filter::Provider,
        ),
        (
            request.carrier_id.is_some(),
            "carrier_id",
            crate::reports::model::Filter::Carrier,
        ),
        (
            request.appointment_type_id.is_some(),
            "appointment_type_id",
            crate::reports::model::Filter::AppointmentType,
        ),
        (
            request.weekday.is_some(),
            "weekday",
            crate::reports::model::Filter::Weekday,
        ),
        (
            request.patient_id.is_some(),
            "patient_id",
            crate::reports::model::Filter::Patient,
        ),
        (
            request.user_id.is_some(),
            "user_id",
            crate::reports::model::Filter::User,
        ),
        (
            request.procedure_code_id.is_some(),
            "procedure_code_id",
            crate::reports::model::Filter::ProcedureCode,
        ),
        (
            request.min_days.is_some(),
            "min_days",
            crate::reports::model::Filter::MinDays,
        ),
        (
            request.group_by.is_some(),
            "group_by",
            crate::reports::model::Filter::GroupBy,
        ),
    ] {
        if present && !def.filters.contains(&filter_enum) {
            return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::UnsupportedFilter(filter_name.to_string()),
            )));
        }
    }

    Ok(request)
}

struct ValidatedShape {
    columns: Vec<String>,
    sort_column: Option<String>,
}

fn validate_columns_and_predicates(
    db: &Db,
    user_id: &str,
    def: &'static ReportDef,
    request: &ReportRequest,
    columns: &[String],
    sort_column: Option<&str>,
    predicates: &[ColumnPredicate],
) -> Result<ValidatedShape, CommandError> {
    let reader = Reader { user_id };
    let col_kinds: BTreeMap<String, ColumnKind> =
        catalog::sample_columns(db, &reader, def, request)
            .map_err(map_report_error)?
            .into_iter()
            .collect();

    let mut seen_cols = BTreeSet::new();
    let mut cleaned_cols = Vec::with_capacity(columns.len());
    for raw in columns {
        let key = raw.trim();
        if !col_kinds.contains_key(key) {
            return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::UnknownColumn(raw.clone()),
            )));
        }
        if seen_cols.contains(key) {
            return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::DuplicateColumn(key.to_string()),
            )));
        }
        seen_cols.extend([key.to_string()]);
        cleaned_cols.push(key.to_string());
    }

    let cleaned_sort = match sort_column.map(str::trim).filter(|s| !s.is_empty()) {
        Some(key) => {
            if !col_kinds.contains_key(key) {
                return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                    SavedWorklistRefusal::UnknownColumn(key.to_string()),
                )));
            }
            Some(key.to_string())
        }
        None => None,
    };

    for predicate in predicates {
        let key = predicate.column.trim();
        let Some(&kind) = col_kinds.get(key) else {
            return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::UnknownColumn(predicate.column.clone()),
            )));
        };
        if matches!(predicate.op, PredicateOp::Gte | PredicateOp::Lte)
            && matches!(
                kind,
                ColumnKind::Money | ColumnKind::Count | ColumnKind::Percent
            )
            && predicate.value.trim().parse::<i64>().is_err()
        {
            return Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
                SavedWorklistRefusal::InvalidPredicateValue(predicate.value.clone()),
            )));
        }
    }

    Ok(ValidatedShape {
        columns: cleaned_cols,
        sort_column: cleaned_sort,
    })
}

pub(crate) fn shape_report(mut report: Report, worklist: &SavedWorklist) -> Report {
    report.title = worklist.name.clone();
    let col_index: BTreeMap<String, (usize, ColumnKind)> = report
        .columns
        .iter()
        .enumerate()
        .map(|(idx, col)| (col.key.clone(), (idx, col.kind)))
        .collect();

    let original_row_count = report.rows.len();
    if !worklist.filters.predicates.is_empty() {
        report.rows.retain(|row| {
            worklist
                .filters
                .predicates
                .iter()
                .all(|pred| row_matches_predicate(row, &col_index, pred))
        });
    }

    if report.rows.len() != original_row_count
        && let Some(totals) = &mut report.totals
    {
        recompute_totals(&report.columns, &report.rows, totals);
    }

    if let Some(sort_col) = worklist.sort_column.as_deref()
        && let Some(&(idx, _)) = col_index.get(sort_col)
    {
        let dir = worklist.sort_dir;
        report.rows.sort_by(|a, b| {
            let ord = compare_cells(a.cells.get(idx), b.cells.get(idx));
            let directed = match dir {
                SortDir::Asc => ord,
                SortDir::Desc => ord.reverse(),
            };
            directed.then_with(|| a.key.cmp(&b.key))
        });
    }

    if !worklist.columns.is_empty() {
        let selected_indices: Vec<usize> = worklist
            .columns
            .iter()
            .filter_map(|key| col_index.get(key).map(|(idx, _)| *idx))
            .collect();
        if !selected_indices.is_empty() {
            let old_columns = std::mem::take(&mut report.columns);
            report.columns = selected_indices
                .iter()
                .map(|&idx| old_columns[idx].clone())
                .collect();
            for row in &mut report.rows {
                let old_cells = std::mem::take(&mut row.cells);
                row.cells = selected_indices
                    .iter()
                    .map(|&idx| old_cells.get(idx).cloned().unwrap_or(Cell::Empty))
                    .collect();
            }
            if let Some(old_totals) = report.totals.take() {
                report.totals = Some(
                    selected_indices
                        .iter()
                        .map(|&idx| old_totals.get(idx).cloned().unwrap_or(Cell::Empty))
                        .collect(),
                );
            }
        }
    }

    report
}

fn row_matches_predicate(
    row: &Row,
    col_index: &BTreeMap<String, (usize, ColumnKind)>,
    pred: &ColumnPredicate,
) -> bool {
    let Some(&(idx, kind)) = col_index.get(pred.column.trim()) else {
        return false;
    };
    let cell = row.cells.get(idx).unwrap_or(&Cell::Empty);
    let target = pred.value.trim();
    match (cell, pred.op) {
        (Cell::Number(value), PredicateOp::Eq) => target
            .parse::<i64>()
            .map(|want| *value == want)
            .unwrap_or(false),
        (Cell::Number(value), PredicateOp::Gte) => target
            .parse::<i64>()
            .map(|want| *value >= want)
            .unwrap_or(false),
        (Cell::Number(value), PredicateOp::Lte) => target
            .parse::<i64>()
            .map(|want| *value <= want)
            .unwrap_or(false),
        (Cell::Number(value), PredicateOp::Contains) => value.to_string().contains(target),
        (Cell::Text(text), PredicateOp::Eq) => text.eq_ignore_ascii_case(target),
        (Cell::Text(text), PredicateOp::Contains) => text
            .to_ascii_lowercase()
            .contains(&target.to_ascii_lowercase()),
        (Cell::Text(text), PredicateOp::Gte) => {
            if kind == ColumnKind::Date {
                text.as_str() >= target
            } else {
                text.to_ascii_lowercase().as_str() >= target.to_ascii_lowercase().as_str()
            }
        }
        (Cell::Text(text), PredicateOp::Lte) => {
            if kind == ColumnKind::Date {
                text.as_str() <= target
            } else {
                text.to_ascii_lowercase().as_str() <= target.to_ascii_lowercase().as_str()
            }
        }
        (Cell::Empty, PredicateOp::Eq) => target.is_empty(),
        (Cell::Empty, _) => false,
    }
}

fn recompute_totals(columns: &[Column], rows: &[Row], totals: &mut [Cell]) {
    for (idx, col) in columns.iter().enumerate() {
        if idx >= totals.len() {
            break;
        }
        if matches!(col.kind, ColumnKind::Money | ColumnKind::Count) {
            let sum: i64 = rows
                .iter()
                .filter_map(|row| match row.cells.get(idx) {
                    Some(Cell::Number(value)) => Some(*value),
                    _ => None,
                })
                .sum();
            totals[idx] = Cell::Number(sum);
        } else if matches!(col.kind, ColumnKind::Percent) {
            totals[idx] = Cell::Empty;
        }
    }
}

fn compare_cells(left: Option<&Cell>, right: Option<&Cell>) -> Ordering {
    match (left.unwrap_or(&Cell::Empty), right.unwrap_or(&Cell::Empty)) {
        (Cell::Empty, Cell::Empty) => Ordering::Equal,
        (Cell::Empty, _) => Ordering::Greater,
        (_, Cell::Empty) => Ordering::Less,
        (Cell::Number(a), Cell::Number(b)) => a.cmp(b),
        (Cell::Text(a), Cell::Text(b)) => a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
        (Cell::Number(a), Cell::Text(b)) => a.to_string().cmp(b),
        (Cell::Text(a), Cell::Number(b)) => a.cmp(&b.to_string()),
    }
}

fn load_worklist_by_id(db: &Db, worklist_id: &str) -> rusqlite::Result<Option<SavedWorklist>> {
    db.conn()
        .query_row(
            "SELECT w.id, w.name, w.source_report, w.filters_json, w.columns_json, \
                    w.sort_column, w.sort_dir, w.shared, w.created_by, u.name, \
                    w.created_at, w.updated_at, w.retired \
             FROM saved_worklist w \
             JOIN user u ON u.id = w.created_by \
             WHERE w.id = ?1",
            [worklist_id],
            row_to_saved_worklist,
        )
        .optional()
}

fn load_visible_active_worklists(db: &Db, user_id: &str) -> rusqlite::Result<Vec<SavedWorklist>> {
    let mut statement = db.conn().prepare(
        "SELECT w.id, w.name, w.source_report, w.filters_json, w.columns_json, \
                w.sort_column, w.sort_dir, w.shared, w.created_by, u.name, \
                w.created_at, w.updated_at, w.retired \
         FROM saved_worklist w \
         JOIN user u ON u.id = w.created_by \
         WHERE w.retired = 0 \
           AND (w.shared = 1 OR w.created_by = ?1) \
         ORDER BY w.shared DESC, lower(w.name) ASC, w.id ASC",
    )?;
    statement
        .query_map([user_id], row_to_saved_worklist)?
        .collect()
}

fn row_to_saved_worklist(row: &rusqlite::Row<'_>) -> rusqlite::Result<SavedWorklist> {
    let source_report: String = row.get(2)?;
    let filters_raw: String = row.get(3)?;
    let columns_raw: String = row.get(4)?;
    let sort_dir_raw: String = row.get(6)?;
    let filters: SavedWorklistFilters = serde_json::from_str(&filters_raw).unwrap_or_default();
    let columns: Vec<String> = serde_json::from_str(&columns_raw).unwrap_or_default();
    let source_title = catalog::find_report(&source_report)
        .map(|def| def.title.to_string())
        .unwrap_or_else(|| source_report.clone());
    Ok(SavedWorklist {
        id: row.get(0)?,
        name: row.get(1)?,
        source_report,
        source_title,
        filters,
        columns,
        sort_column: row.get(5)?,
        sort_dir: SortDir::parse(&sort_dir_raw).unwrap_or(SortDir::Asc),
        shared: row.get::<_, i64>(7)? != 0,
        created_by: row.get(8)?,
        created_by_name: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        retired: row.get::<_, i64>(12)? != 0,
    })
}

fn clean_opt(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn map_report_error(failure: ReportError) -> CommandError {
    match failure {
        ReportError::Command(inner) => inner,
        ReportError::NotFound => {
            CommandError::SavedWorklist(SavedWorklistError::Refused(SavedWorklistRefusal::NotFound))
        }
        ReportError::InvalidDate | ReportError::MissingDate(_) => CommandError::SavedWorklist(
            SavedWorklistError::Refused(SavedWorklistRefusal::InvalidDateRange),
        ),
        ReportError::Invalid(field) => CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnsupportedFilter(field.to_string()),
        )),
    }
}

fn refusal_from_command_error(failure: CommandError) -> SavedWorklistError {
    match failure {
        CommandError::SavedWorklist(inner) => inner,
        CommandError::Database(inner) => SavedWorklistError::Database(inner),
        _ => SavedWorklistError::Refused(SavedWorklistRefusal::InvalidDateRange),
    }
}
