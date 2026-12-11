use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::dates::{date_text, parse_date};
use prakari::fee_catalog::{self, FeeCatalogError, NewDhmoPlan, NewFee};
use prakari::organization::{self, OfficeBillingConfig};
use prakari::procedure_codes;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, nonempty, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    CreateDhmoPlanRequest, FeeScheduleSummaryPayload, FeeSetPayload, InsurancePlanPayload,
    OfficeBillingConfigPayload, PlanOfficeFeeSchedulePayload, ProcedureCodeSummaryPayload,
    ProviderPlanNetworkStatusPayload, ProviderPlanNetworksPayload, SetFeeRequest,
    SetOfficeBillingConfigRequest, SetPlanOfficeFeeScheduleRequest, SetProviderPlanNetworkRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/offices/{office_id}/billing-config",
            get(read_office_billing_config).put(put_office_billing_config),
        )
        .route(
            "/plan-office-fee-schedules",
            get(read_plan_office_fee_schedules).put(put_plan_office_fee_schedule),
        )
        .route("/dhmo-plans", post(post_dhmo_plan))
        .route("/fee-schedules", get(read_fee_schedules))
        .route("/fee-schedules/{fee_schedule_id}/fees", post(post_fee))
        .route(
            "/provider-plan-networks",
            get(read_provider_plan_networks).post(post_provider_plan_network),
        )
        .route("/procedure-codes", get(read_procedure_codes))
        .route("/report-procedure-codes", get(read_report_procedure_codes))
}

async fn read_fee_schedules(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<FeeScheduleSummaryPayload>>, ApiError> {
    let schedules = app
        .run_read(caller, |db, reader| {
            fee_catalog::list_fee_schedules(db, reader)
                .map(|rows| {
                    rows.into_iter()
                        .map(FeeScheduleSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await?;
    Ok(Json(schedules))
}

async fn read_procedure_codes(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ProcedureCodeSummaryPayload>>, ApiError> {
    let codes = app
        .run_read(caller, |db, reader| {
            procedure_codes::list_procedure_codes(db, reader)
                .map(|rows| {
                    rows.into_iter()
                        .map(ProcedureCodeSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await?;
    Ok(Json(codes))
}

async fn read_report_procedure_codes(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ProcedureCodeSummaryPayload>>, ApiError> {
    let codes = app
        .run_read(caller, |db, reader| {
            procedure_codes::list_report_procedure_codes(db, reader)
                .map(|rows| {
                    rows.into_iter()
                        .map(ProcedureCodeSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await?;
    Ok(Json(codes))
}

async fn post_fee(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(fee_schedule_id): Path<String>,
    StrictJson(body): StrictJson<SetFeeRequest>,
) -> Result<Json<FeeSetPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let effective_from = parse_date(&body.effective_from).ok_or(ApiError::InvalidDate)?;
    let key = body.idempotency_key.clone();
    let stored = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&fee_schedule_id, &body)),
            move |db, request| {
                let new_fee = NewFee {
                    fee_schedule_id: &fee_schedule_id,
                    procedure_code_id: &body.procedure_code_id,
                    effective_from,
                    amount_cents: body.amount_cents,
                    office_id: nonempty(body.office_id.as_deref()),
                    provider_id: nonempty(body.provider_id.as_deref()),
                };
                fee_catalog::set_fee(db, request, &new_fee)
                    .map(|_| FeeSetPayload {
                        fee_schedule_id,
                        procedure_code_id: body.procedure_code_id,
                        effective_from: date_text(effective_from),
                        amount_cents: body.amount_cents,
                    })
                    .map_err(fee_failure)
            },
        )
        .await?;
    Ok(Json(stored))
}

async fn read_provider_plan_networks(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<ProviderPlanNetworksPayload>, ApiError> {
    let networks = app
        .run_read(caller, |db, reader| {
            fee_catalog::list_provider_plan_networks(db, reader)
                .map(ProviderPlanNetworksPayload::from)
                .map_err(fee_failure)
        })
        .await?;
    Ok(Json(networks))
}

async fn post_provider_plan_network(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetProviderPlanNetworkRequest>,
) -> Result<Json<ProviderPlanNetworkStatusPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let saved = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            fee_catalog::set_provider_plan_network(
                db,
                request,
                &body.provider_id,
                &body.insurance_plan_id,
                body.in_network,
            )
            .map(ProviderPlanNetworkStatusPayload::from)
            .map_err(fee_failure)
        })
        .await?;
    Ok(Json(saved))
}

async fn post_dhmo_plan(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<CreateDhmoPlanRequest>,
) -> Result<Json<InsurancePlanPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let created = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let plan = NewDhmoPlan {
                carrier_name: &body.carrier_name,
                plan_name: &body.name,
                monthly_capitation_cents: body.monthly_capitation_cents,
                fee_schedule_id: &body.fee_schedule_id,
            };
            fee_catalog::create_dhmo_plan(db, request, &plan)
                .map(InsurancePlanPayload::from)
                .map_err(dhmo_plan_failure)
        })
        .await?;
    Ok(Json(created))
}

fn dhmo_plan_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::FeeCatalog(FeeCatalogError::UnknownFeeSchedule) => {
            ApiError::UnknownResource("unknown_fee_schedule")
        }
        other => fee_failure(other),
    }
}

fn fee_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::FeeCatalog(error) => fee_catalog_refusal(error),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    })
}

fn fee_catalog_refusal(error: FeeCatalogError) -> ApiError {
    match error {
        FeeCatalogError::UnknownFeeSchedule => ApiError::NotFound,
        FeeCatalogError::UnknownProcedureCode => {
            ApiError::UnknownResource("unknown_procedure_code")
        }
        FeeCatalogError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
        FeeCatalogError::UnknownProvider => ApiError::UnknownResource("unknown_provider"),
        FeeCatalogError::UnknownInsurancePlan => {
            ApiError::UnknownResource("unknown_insurance_plan")
        }
        FeeCatalogError::NegativeFee => {
            refusal("negative_fee", "The fee cannot be less than zero.")
        }
        FeeCatalogError::CarrierNameRequired => {
            refusal("carrier_name_required", "Enter the insurance carrier name.")
        }
        FeeCatalogError::PlanNameRequired => {
            refusal("plan_name_required", "Enter the DHMO plan name.")
        }
        FeeCatalogError::NegativeCapitation => refusal(
            "negative_capitation",
            "Monthly capitation cannot be less than zero.",
        ),
    }
}

async fn read_office_billing_config(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
) -> Result<Json<OfficeBillingConfigPayload>, ApiError> {
    let summary = app
        .run_read(caller, move |db, reader| {
            organization::office_billing_config(db, reader, &office_id)
                .map_err(office_billing_failure)
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(OfficeBillingConfigPayload::from(summary)))
}

async fn put_office_billing_config(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
    StrictJson(body): StrictJson<SetOfficeBillingConfigRequest>,
) -> Result<Json<OfficeBillingConfigPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let config = OfficeBillingConfig {
                billing_npi: body.billing_npi.as_deref(),
                tax_id: body.tax_id.as_deref(),
                default_fee_schedule_id: body.default_fee_schedule_id.as_deref(),
                require_inter_office_travel_minutes: body.require_inter_office_travel_minutes,
            };
            organization::set_office_billing_config(db, request, &office_id, &config)
                .map(OfficeBillingConfigPayload::from)
                .map_err(office_billing_failure)
        })
        .await?;
    Ok(Json(updated))
}

async fn read_plan_office_fee_schedules(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<PlanOfficeFeeSchedulePayload>>, ApiError> {
    let rows = app
        .run_read(caller, |db, reader| {
            fee_catalog::list_plan_office_fee_schedules(db, reader)
                .map(|list| {
                    list.into_iter()
                        .map(PlanOfficeFeeSchedulePayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn put_plan_office_fee_schedule(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetPlanOfficeFeeScheduleRequest>,
) -> Result<Json<Option<PlanOfficeFeeSchedulePayload>>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            fee_catalog::set_plan_office_fee_schedule(
                db,
                request,
                &body.insurance_plan_id,
                &body.office_id,
                body.allowed_fee_schedule_id.as_deref(),
            )
            .map(|opt| opt.map(PlanOfficeFeeSchedulePayload::from))
            .map_err(dhmo_plan_failure)
        })
        .await?;
    Ok(Json(updated))
}

fn office_billing_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Setup(error) => match error {
            organization::SetupError::UnknownOffice => ApiError::NotFound,
            organization::SetupError::UnknownFeeSchedule => {
                ApiError::UnknownResource("unknown_fee_schedule")
            }
            other => refusal(other.code(), other.sentence()),
        },
        other => ApiError::internal(other),
    })
}
