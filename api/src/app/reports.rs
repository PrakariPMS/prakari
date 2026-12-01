use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use prakari::commands::Reader;
use prakari::dates::parse_date;
use prakari::reports::catalog::{self, CsvExport};
use prakari::reports::model::{PeriodName, ReportError, ReportRequest};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{ApiError, AppState, Params, ReportAuthenticated};
use crate::payload::{ReportIndexEntryPayload, ReportPayload};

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

pub(super) async fn read_reports_index(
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

pub(super) async fn read_report(
    State(app): State<AppState>,
    caller: ReportAuthenticated,
    Path(name): Path<String>,
    Params(query): Params<ReportQuery>,
) -> Result<Response, ApiError> {
    let (request, format) = query.into_request()?;
    tokio::spawn(async move {
        let pending = app
            .store
            .report(move |db| {
                let reader = Reader {
                    user_id: &caller.user_id,
                };
                catalog::read_for_audit(db, &reader, &name, &request)
            })
            .await
            .map_err(ApiError::internal)?
            .map_err(report_failure)?;
        match format {
            OutputFormat::Json => {
                let report = app
                    .store
                    .report_write(move |db| pending.finish(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                Ok(Json(ReportPayload::from(report)).into_response())
            }
            OutputFormat::Csv => {
                let exported = app
                    .store
                    .report_write(move |db| pending.finish_export(db))
                    .await
                    .map_err(ApiError::internal)?
                    .map_err(report_failure)?;
                csv_response(exported)
            }
        }
    })
    .await
    .map_err(ApiError::internal)?
}
