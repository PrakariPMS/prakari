use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::reports::catalog::{self, CsvExport};
use prakari::reports::model::{PeriodName, ReportError, ReportRequest};
use prakari::saved_worklists::{
    self, NewSavedWorklist, SavedWorklistError, SavedWorklistFilters, SavedWorklistRefusal,
    UpdateSavedWorklist,
};
use prakari::worklist_batch::{
    self, WorklistBatchError, WorklistBatchExecuteRequest, WorklistBatchPreviewRequest,
    WorklistBatchRefusal,
};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, Params, ReportAuthenticated, StrictJson,
    payload_hash, refusal,
};
use crate::payload::{
    CreateSavedWorklistRequest, ExecuteWorklistBatchRequest, PreviewWorklistBatchRequest,
    ReportIndexEntryPayload, ReportPayload, RetireSavedWorklistRequest, SavedWorklistPayload,
    SetWorklistBatchPolicyRequest, UpdateSavedWorklistRequest, WorklistBatchPolicyPayload,
    WorklistBatchPreviewPayload, WorklistBatchResultPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/reports", get(read_reports_index))
        .query_route("/reports/{name}", get(read_report))
        .route(
            "/worklists/saved",
            get(read_saved_worklists).post(post_saved_worklist),
        )
        .route("/worklists/saved/{worklist_id}", put(put_saved_worklist))
        .route(
            "/worklists/saved/{worklist_id}/retire",
            post(post_retire_saved_worklist),
        )
        .query_route(
            "/worklists/saved/{worklist_id}/run",
            get(read_saved_worklist_run),
        )
        .route(
            "/worklists/batch/preview",
            post(post_worklist_batch_preview),
        )
        .route(
            "/worklists/batch/execute",
            post(post_worklist_batch_execute),
        )
        .route(
            "/practice/worklist-batch-policy",
            get(read_worklist_batch_policy).put(put_worklist_batch_policy),
        )
}

const EXPORT_ROW_COUNT_HEADER: HeaderName = HeaderName::from_static("x-export-row-count");

enum OutputFormat {
    Json,
    Csv,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportQuery {
    period: Option<String>,
    from: Option<String>,
    to: Option<String>,
    office_id: Option<String>,
    provider_id: Option<String>,
    carrier_id: Option<String>,
    appointment_type_id: Option<String>,
    weekday: Option<String>,
    patient_id: Option<String>,
    user_id: Option<String>,
    procedure_code_id: Option<String>,
    min_days: Option<String>,
    group_by: Option<String>,
    drill: Option<String>,
    format: Option<String>,
}

impl ReportQuery {
    fn into_request(self) -> Result<(ReportRequest, OutputFormat), ApiError> {
        let format = match self.format.as_deref() {
            None => OutputFormat::Json,
            Some("csv") => OutputFormat::Csv,
            Some(_) => return Err(ApiError::InvalidQuery),
        };
        let period = self
            .period
            .as_deref()
            .map(|text| PeriodName::parse(text).ok_or(ApiError::InvalidQuery))
            .transpose()?;
        let day = |text: Option<String>| {
            text.as_deref()
                .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
                .transpose()
        };
        let min_days = self
            .min_days
            .as_deref()
            .map(|text| text.parse::<u32>().map_err(|_| ApiError::InvalidQuery))
            .transpose()?;
        Ok((
            ReportRequest {
                period,
                from: day(self.from)?,
                to: day(self.to)?,
                office_id: self.office_id,
                provider_id: self.provider_id,
                carrier_id: self.carrier_id,
                appointment_type_id: self.appointment_type_id,
                weekday: self.weekday,
                patient_id: self.patient_id,
                user_id: self.user_id,
                procedure_code_id: self.procedure_code_id,
                min_days,
                group_by: self.group_by,
                drill: self.drill,
            },
            format,
        ))
    }
}

fn report_failure(failure: ReportError) -> ApiError {
    match failure {
        ReportError::NotFound => ApiError::NotFound,
        ReportError::InvalidDate => ApiError::InvalidDate,
        ReportError::Invalid(_) => ApiError::InvalidQuery,
        ReportError::MissingDate(name) => ApiError::InvalidQueryParameter(format!(
            "Give {name} as well: explicit dates need both from and to."
        )),
        ReportError::Command(failure) => money_failure(failure),
    }
}

fn csv_response(export: CsvExport) -> Result<Response, ApiError> {
    let disposition =
        HeaderValue::from_str(&format!("attachment; filename=\"{}\"", export.filename))
            .map_err(ApiError::internal)?;
    let row_count =
        HeaderValue::from_str(&export.row_count.to_string()).map_err(ApiError::internal)?;
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/csv; charset=utf-8"),
            ),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (EXPORT_ROW_COUNT_HEADER, row_count),
        ],
        export.csv,
    )
        .into_response())
}

async fn read_reports_index(
    State(app): State<AppState>,
    caller: ReportAuthenticated,
) -> Result<Json<Vec<ReportIndexEntryPayload>>, ApiError> {
    let entries = app
        .store
        .report(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            catalog::index(db, &reader).map(|defs| {
                defs.into_iter()
                    .map(ReportIndexEntryPayload::from)
                    .collect::<Vec<_>>()
            })
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    Ok(Json(entries))
}

async fn read_report(
    State(app): State<AppState>,
    caller: ReportAuthenticated,
    Path(name): Path<String>,
    Params(query): Params<ReportQuery>,
) -> Result<Response, ApiError> {
    let (request, format) = query.into_request()?;
    let route = crate::metrics::current_route();
    tokio::spawn(crate::metrics::scope_route(route, async move {
        match format {
            OutputFormat::Json => {
                let pending = app
                    .store
                    .report(move |db| {
                        let reader = Reader {
                            user_id: &caller.user_id,
                        };
                        db.in_transaction(|db| {
                            catalog::read_for_audit(db, &reader, &name, &request)
                        })
                    })
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                let report = app
                    .store
                    .report_write(move |db| pending.finish(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                Ok(Json(ReportPayload::from(report)).into_response())
            }
            OutputFormat::Csv => {
                let prepared = app
                    .store
                    .report(move |db| {
                        let reader = Reader {
                            user_id: &caller.user_id,
                        };
                        db.in_transaction(|db| {
                            catalog::read_for_audit(db, &reader, &name, &request)
                        })
                        .map(catalog::PendingReport::prepare_export)
                    })
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                let exported = app
                    .store
                    .report_write(move |db| prepared.finish(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                csv_response(exported)
            }
        }
    }))
    .await
    .map_err(ApiError::internal)?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedWorklistRunQuery {
    drill: Option<String>,
    format: Option<String>,
}

fn saved_worklist_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SavedWorklist(SavedWorklistError::Refused(reason)) => match reason {
            SavedWorklistRefusal::NotFound => ApiError::NotFound,
            SavedWorklistRefusal::BlankName => {
                refusal("saved_worklist_blank_name", "Worklist name is required.")
            }
            SavedWorklistRefusal::UnknownSourceReport(_) => refusal(
                "saved_worklist_unknown_source",
                "Source report is not in the allowlisted report catalog.",
            ),
            SavedWorklistRefusal::UnsupportedFilter(_) => refusal(
                "saved_worklist_unsupported_filter",
                "Filter is not supported by the selected source report.",
            ),
            SavedWorklistRefusal::InvalidPeriod(_) => refusal(
                "saved_worklist_invalid_period",
                "Period name is not recognized.",
            ),
            SavedWorklistRefusal::InvalidDateRange => refusal(
                "saved_worklist_invalid_dates",
                "Provide valid from and to dates with from on or before to.",
            ),
            SavedWorklistRefusal::UnknownColumn(_) => refusal(
                "saved_worklist_unknown_column",
                "Selected column does not exist on the source report.",
            ),
            SavedWorklistRefusal::DuplicateColumn(_) => refusal(
                "saved_worklist_duplicate_column",
                "Columns cannot be listed more than once.",
            ),
            SavedWorklistRefusal::InvalidPredicateValue(_) => refusal(
                "saved_worklist_invalid_predicate",
                "Numeric predicate requires a whole number value.",
            ),
            SavedWorklistRefusal::NotOwner => refusal(
                "saved_worklist_not_owner",
                "Only the creator or an office administrator can modify this worklist.",
            ),
            SavedWorklistRefusal::AlreadyRetired => refusal(
                "saved_worklist_already_retired",
                "This saved worklist is already retired.",
            ),
        },
        other => money_failure(other),
    }
}

async fn read_saved_worklists(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<SavedWorklistPayload>>, ApiError> {
    let items = app
        .run_read(caller, |db, reader| {
            saved_worklists::list_saved_worklists(db, reader)
                .map(|rows| rows.into_iter().map(Into::into).collect())
                .map_err(saved_worklist_failure)
        })
        .await?;
    Ok(Json(items))
}

async fn post_saved_worklist(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<CreateSavedWorklistRequest>,
) -> Result<(StatusCode, Json<SavedWorklistPayload>), ApiError> {
    let request_hash = payload_hash(&body)?;
    let filters: SavedWorklistFilters = body.filters.into();
    let item = app
        .run_call(move |db| {
            let req = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            saved_worklists::create_saved_worklist(
                db,
                &req,
                &NewSavedWorklist {
                    name: &body.name,
                    source_report: &body.source_report,
                    filters: &filters,
                    columns: &body.columns,
                    sort_column: body.sort_column.as_deref(),
                    sort_dir: body.sort_dir.into(),
                    shared: body.shared,
                },
            )
            .map(Into::into)
            .map_err(saved_worklist_failure)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(item)))
}

async fn put_saved_worklist(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(worklist_id): Path<String>,
    StrictJson(body): StrictJson<UpdateSavedWorklistRequest>,
) -> Result<Json<SavedWorklistPayload>, ApiError> {
    let request_hash = payload_hash(&body)?;
    let filters: SavedWorklistFilters = body.filters.into();
    let item = app
        .run_call(move |db| {
            let req = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            saved_worklists::update_saved_worklist(
                db,
                &req,
                &worklist_id,
                &UpdateSavedWorklist {
                    name: &body.name,
                    filters: &filters,
                    columns: &body.columns,
                    sort_column: body.sort_column.as_deref(),
                    sort_dir: body.sort_dir.into(),
                    shared: body.shared,
                },
            )
            .map(Into::into)
            .map_err(saved_worklist_failure)
        })
        .await?;
    Ok(Json(item))
}

async fn post_retire_saved_worklist(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(worklist_id): Path<String>,
    StrictJson(body): StrictJson<RetireSavedWorklistRequest>,
) -> Result<Json<SavedWorklistPayload>, ApiError> {
    let request_hash = payload_hash(&body)?;
    let item = app
        .run_call(move |db| {
            let req = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            saved_worklists::retire_saved_worklist(db, &req, &worklist_id)
                .map(Into::into)
                .map_err(saved_worklist_failure)
        })
        .await?;
    Ok(Json(item))
}

async fn read_saved_worklist_run(
    State(app): State<AppState>,
    caller: ReportAuthenticated,
    Path(worklist_id): Path<String>,
    Params(query): Params<SavedWorklistRunQuery>,
) -> Result<Response, ApiError> {
    let format = match query.format.as_deref() {
        None => OutputFormat::Json,
        Some("csv") => OutputFormat::Csv,
        Some(_) => return Err(ApiError::InvalidQuery),
    };
    let drill = query.drill;
    let route = crate::metrics::current_route();
    tokio::spawn(crate::metrics::scope_route(route, async move {
        match format {
            OutputFormat::Json => {
                let pending = app
                    .store
                    .report(move |db| {
                        let reader = Reader {
                            user_id: &caller.user_id,
                        };
                        saved_worklists::read_saved_worklist_for_audit(
                            db,
                            &reader,
                            &worklist_id,
                            drill.as_deref(),
                        )
                    })
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(saved_worklist_failure)?;
                let report = app
                    .store
                    .report_write(move |db| pending.finish(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(saved_worklist_failure)?;
                Ok(Json(ReportPayload::from(report)).into_response())
            }
            OutputFormat::Csv => {
                let prepared = app
                    .store
                    .report(move |db| {
                        let reader = Reader {
                            user_id: &caller.user_id,
                        };
                        saved_worklists::read_saved_worklist_csv_for_audit(
                            db,
                            &reader,
                            &worklist_id,
                            drill.as_deref(),
                        )
                    })
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(saved_worklist_failure)?;
                let exported = app
                    .store
                    .report_write(move |db| prepared.finish(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(saved_worklist_failure)?;
                csv_response(exported)
            }
        }
    }))
    .await
    .map_err(ApiError::internal)?
}

fn worklist_batch_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::WorklistBatch(WorklistBatchError::Refused(reason)) => match reason {
            WorklistBatchRefusal::InvalidMaxBatchSize => refusal(
                "worklist_batch_invalid_cap",
                "Maximum batch size must be between 1 and 500.",
            ),
            WorklistBatchRefusal::EmptyMessagePayload => {
                refusal("worklist_batch_empty_message", "Message text is required.")
            }
            WorklistBatchRefusal::BlankTaskTitle => {
                refusal("worklist_batch_blank_title", "Task title is required.")
            }
            WorklistBatchRefusal::BlankPreviewHash => refusal(
                "worklist_batch_missing_preview_hash",
                "Preview hash is required before executing a batch action.",
            ),
            WorklistBatchRefusal::PreviewHashMismatch => refusal(
                "worklist_batch_preview_mismatch",
                "The matched cohort changed since preview. Run preview again before executing.",
            ),
            WorklistBatchRefusal::ExceedsBatchCap { .. } => refusal(
                "worklist_batch_exceeds_cap",
                "Eligible row count exceeds the practice batch size cap. Narrow your filter before executing.",
            ),
            WorklistBatchRefusal::EmptyEligibleBatch => refusal(
                "worklist_batch_empty",
                "No eligible patients remain after consent and outreach checks.",
            ),
            WorklistBatchRefusal::UnknownSourceReport(_) => refusal(
                "worklist_batch_unknown_source",
                "Source report is not in the allowlisted report catalog.",
            ),
            WorklistBatchRefusal::UnknownWorklist => ApiError::NotFound,
            WorklistBatchRefusal::UnsupportedFilter(_) => refusal(
                "worklist_batch_unsupported_filter",
                "Filter is not supported by the selected source report.",
            ),
            WorklistBatchRefusal::MissingOffice => refusal(
                "worklist_batch_missing_office",
                "No office could be resolved for this batch action.",
            ),
            WorklistBatchRefusal::ActionFailed(_) => refusal(
                "worklist_batch_action_failed",
                "Batch action failed and no changes were written.",
            ),
        },
        other => saved_worklist_failure(other),
    }
}

async fn read_worklist_batch_policy(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<WorklistBatchPolicyPayload>, ApiError> {
    let policy = app
        .run_read(caller, |db, reader| {
            worklist_batch::worklist_batch_policy(db, reader)
                .map(Into::into)
                .map_err(worklist_batch_failure)
        })
        .await?;
    Ok(Json(policy))
}

async fn put_worklist_batch_policy(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetWorklistBatchPolicyRequest>,
) -> Result<Json<WorklistBatchPolicyPayload>, ApiError> {
    let request_hash = payload_hash(&body)?;
    let policy = app
        .run_call(move |db| {
            let req = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            worklist_batch::set_worklist_batch_policy(db, &req, body.max_batch_size)
                .map(Into::into)
                .map_err(worklist_batch_failure)
        })
        .await?;
    Ok(Json(policy))
}

async fn post_worklist_batch_preview(
    State(app): State<AppState>,
    caller: ReportAuthenticated,
    StrictJson(body): StrictJson<PreviewWorklistBatchRequest>,
) -> Result<Json<WorklistBatchPreviewPayload>, ApiError> {
    let action = body.action.into_core().map_err(|_| ApiError::InvalidDate)?;
    let input = WorklistBatchPreviewRequest {
        target: body.target.into(),
        action,
    };
    let route = crate::metrics::current_route();
    tokio::spawn(crate::metrics::scope_route(route, async move {
        let pending = app
            .store
            .report(move |db| {
                let reader = Reader {
                    user_id: &caller.user_id,
                };
                worklist_batch::preview_worklist_batch_for_audit(db, &reader, &input)
            })
            .await
            .map_err(ApiError::internal)?
            .map_err(worklist_batch_failure)?;
        let preview = app
            .store
            .report_write(move |db| pending.finish(db))
            .await
            .map_err(ApiError::internal)?
            .map_err(worklist_batch_failure)?;
        Ok(Json(preview.into()))
    }))
    .await
    .map_err(ApiError::internal)?
}

async fn post_worklist_batch_execute(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<ExecuteWorklistBatchRequest>,
) -> Result<Json<WorklistBatchResultPayload>, ApiError> {
    let request_hash = payload_hash(&body)?;
    let action = body.action.into_core().map_err(|_| ApiError::InvalidDate)?;
    let idempotency_key = body.idempotency_key;
    let input = WorklistBatchExecuteRequest {
        target: body.target.into(),
        action,
        preview_hash: body.preview_hash,
    };
    let result = app
        .run_call(move |db| {
            let req = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            worklist_batch::execute_worklist_batch(db, &req, &input)
                .map(Into::into)
                .map_err(worklist_batch_failure)
        })
        .await?;
    Ok(Json(result))
}
