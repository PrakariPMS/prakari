use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::{date_text, parse_date};
use prakari::fee_catalog::{self, FeeCatalogError, NewDhmoPlan, NewFee};
use prakari::procedure_codes;

use super::{ApiError, AppState, Authenticated, nonempty, payload_hash, refusal, zone_failure};
use crate::payload::{
    CreateDhmoPlanRequest, FeeScheduleSummaryPayload, FeeSetPayload, InsurancePlanPayload,
    ProcedureCodeSummaryPayload, ProviderPlanNetworkStatusPayload, ProviderPlanNetworksPayload,
    SetFeeRequest, SetProviderPlanNetworkRequest,
};

pub(super) async fn read_fee_schedules(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<FeeScheduleSummaryPayload>>, ApiError> {
    let user_id = caller.user_id;
    let schedules = app
        .store
        .call(move |db| {
            fee_catalog::list_fee_schedules(db, &Reader { user_id: &user_id })
                .map(|rows| {
                    rows.into_iter()
                        .map(FeeScheduleSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(schedules))
}

pub(super) async fn read_procedure_codes(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ProcedureCodeSummaryPayload>>, ApiError> {
    let user_id = caller.user_id;
    let codes = app
        .store
        .call(move |db| {
            procedure_codes::list_procedure_codes(db, &Reader { user_id: &user_id })
                .map(|rows| {
                    rows.into_iter()
                        .map(ProcedureCodeSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(codes))
}

pub(super) async fn read_report_procedure_codes(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ProcedureCodeSummaryPayload>>, ApiError> {
    let user_id = caller.user_id;
    let codes = app
        .store
        .call(move |db| {
            procedure_codes::list_report_procedure_codes(db, &Reader { user_id: &user_id })
                .map(|rows| {
                    rows.into_iter()
                        .map(ProcedureCodeSummaryPayload::from)
                        .collect()
                })
                .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(codes))
}

pub(super) async fn post_fee(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(fee_schedule_id): Path<String>,
    body: Result<Json<SetFeeRequest>, JsonRejection>,
) -> Result<Json<FeeSetPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let effective_from = parse_date(&body.effective_from).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&fee_schedule_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let new_fee = NewFee {
                fee_schedule_id: &fee_schedule_id,
                procedure_code_id: &body.procedure_code_id,
                effective_from,
                amount_cents: body.amount_cents,
                office_id: nonempty(body.office_id.as_deref()),
                provider_id: nonempty(body.provider_id.as_deref()),
            };
            fee_catalog::set_fee(db, &request, &new_fee)
                .map(|_| FeeSetPayload {
                    fee_schedule_id,
                    procedure_code_id: body.procedure_code_id,
                    effective_from: date_text(effective_from),
                    amount_cents: body.amount_cents,
                })
                .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored))
}

pub(super) async fn read_provider_plan_networks(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<ProviderPlanNetworksPayload>, ApiError> {
    let user_id = caller.user_id;
    let networks = app
        .store
        .call(move |db| {
            fee_catalog::list_provider_plan_networks(db, &Reader { user_id: &user_id })
                .map(ProviderPlanNetworksPayload::from)
                .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(networks))
}

pub(super) async fn post_provider_plan_network(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetProviderPlanNetworkRequest>, JsonRejection>,
) -> Result<Json<ProviderPlanNetworkStatusPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let saved = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            fee_catalog::set_provider_plan_network(
                db,
                &request,
                &body.provider_id,
                &body.insurance_plan_id,
                body.in_network,
            )
            .map(ProviderPlanNetworkStatusPayload::from)
            .map_err(fee_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(saved))
}

pub(super) async fn post_dhmo_plan(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<CreateDhmoPlanRequest>, JsonRejection>,
) -> Result<Json<InsurancePlanPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let plan = NewDhmoPlan {
                carrier_name: &body.carrier_name,
                plan_name: &body.name,
                monthly_capitation_cents: body.monthly_capitation_cents,
                fee_schedule_id: &body.fee_schedule_id,
            };
            fee_catalog::create_dhmo_plan(db, &request, &plan)
                .map(InsurancePlanPayload::from)
                .map_err(dhmo_plan_failure)
        })
        .await
        .map_err(ApiError::internal)??;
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
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::FeeCatalog(error) => fee_catalog_refusal(error),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    }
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
