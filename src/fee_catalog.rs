use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::registration::{PlanKind, PlanListing};

pub const NO_PROVIDER: &str = "";

const LIST_FEE_SCHEDULES: &str = "list_fee_schedules";
const SET_FEE: &str = "set_fee";
const FEE_TABLE: &str = "fee";
const LIST_PROVIDER_PLAN_NETWORKS: &str = "list_provider_plan_networks";
const SET_PROVIDER_PLAN_NETWORK: &str = "set_provider_plan_network";
const PROVIDER_PLAN_NETWORK_TABLE: &str = "provider_plan_network";
const LIST_PLAN_OFFICE_FEE_SCHEDULES: &str = "list_plan_office_fee_schedules";
const SET_PLAN_OFFICE_FEE_SCHEDULE: &str = "set_plan_office_fee_schedule";
const PLAN_OFFICE_FEE_SCHEDULE_TABLE: &str = "insurance_plan_office_fee_schedule";
const CREATE_DHMO_PLAN: &str = "create_dhmo_plan";
const INSURANCE_PLAN_TABLE: &str = "insurance_plan";
const CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeeCatalogError {
    UnknownFeeSchedule,
    UnknownProcedureCode,
    UnknownOffice,
    UnknownProvider,
    UnknownInsurancePlan,
    NegativeFee,
    CarrierNameRequired,
    PlanNameRequired,
    NegativeCapitation,
}

impl From<FeeCatalogError> for CommandError {
    fn from(failure: FeeCatalogError) -> Self {
        CommandError::FeeCatalog(failure)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewFee<'a> {
    pub fee_schedule_id: &'a str,
    pub procedure_code_id: &'a str,
    pub effective_from: NaiveDate,
    pub amount_cents: i64,
    pub office_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeeScheduleSummary {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkProvider {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPlan {
    pub insurance_plan_id: String,
    pub carrier_name: String,
    pub plan_name: String,
    pub has_allowed_schedule: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPlanNetworkStatus {
    pub provider_id: String,
    pub insurance_plan_id: String,
    pub in_network: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPlanNetworks {
    pub providers: Vec<NetworkProvider>,
    pub plans: Vec<NetworkPlan>,
    pub statuses: Vec<ProviderPlanNetworkStatus>,
}

pub fn list_fee_schedules(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<FeeScheduleSummary>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_FEE_SCHEDULES,
        CATALOG,
        ReadTarget::Query,
        load_fee_schedules,
    )
}

pub fn list_provider_plan_networks(
    db: &Db,
    reader: &Reader,
) -> Result<ProviderPlanNetworks, CommandError> {
    commands::read(
        db,
        reader,
        LIST_PROVIDER_PLAN_NETWORKS,
        CATALOG,
        ReadTarget::Query,
        load_provider_plan_networks,
    )
}

pub fn set_provider_plan_network(
    db: &Db,
    request: &CommandRequest,
    provider_id: &str,
    insurance_plan_id: &str,
    in_network: bool,
) -> Result<ProviderPlanNetworkStatus, CommandError> {
    let target = format!("{provider_id}:{insurance_plan_id}");
    commands::run_refusable(
        db,
        SET_PROVIDER_PLAN_NETWORK,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            write_provider_plan_network(db, provider_id, insurance_plan_id, in_network)?;
            commands::audit_success(
                db,
                request,
                SET_PROVIDER_PLAN_NETWORK,
                PROVIDER_PLAN_NETWORK_TABLE,
                &target,
                None,
                command_id,
            )?;
            Ok(target.clone())
        },
    )?;
    let allowed_fee_schedule_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT allowed_fee_schedule_id FROM insurance_plan WHERE id = ?1",
            [insurance_plan_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let effective = provider_is_in_network(
        db,
        provider_id,
        insurance_plan_id,
        allowed_fee_schedule_id.as_deref(),
    )?;
    Ok(ProviderPlanNetworkStatus {
        provider_id: provider_id.to_string(),
        insurance_plan_id: insurance_plan_id.to_string(),
        in_network: effective,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanOfficeFeeSchedule {
    pub insurance_plan_id: String,
    pub office_id: String,
    pub allowed_fee_schedule_id: String,
}

pub fn list_plan_office_fee_schedules(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<PlanOfficeFeeSchedule>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_PLAN_OFFICE_FEE_SCHEDULES,
        CATALOG,
        ReadTarget::Query,
        |db| {
            let mut stmt = db.conn().prepare(
                "SELECT insurance_plan_id, office_id, allowed_fee_schedule_id \
                 FROM insurance_plan_office_fee_schedule \
                 ORDER BY insurance_plan_id, office_id",
            )?;
            stmt.query_map([], |row| {
                Ok(PlanOfficeFeeSchedule {
                    insurance_plan_id: row.get(0)?,
                    office_id: row.get(1)?,
                    allowed_fee_schedule_id: row.get(2)?,
                })
            })?
            .collect()
        },
    )
}

pub fn set_plan_office_fee_schedule(
    db: &Db,
    request: &CommandRequest,
    insurance_plan_id: &str,
    office_id: &str,
    allowed_fee_schedule_id: Option<&str>,
) -> Result<Option<PlanOfficeFeeSchedule>, CommandError> {
    let target = format!("{insurance_plan_id}:{office_id}");
    commands::run_refusable(
        db,
        SET_PLAN_OFFICE_FEE_SCHEDULE,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let plan_exists: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM insurance_plan WHERE id = ?1)",
                [insurance_plan_id],
                |row| row.get(0),
            )?;
            if !plan_exists {
                return Err(FeeCatalogError::UnknownInsurancePlan.into());
            }
            let office_exists: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM office WHERE id = ?1)",
                [office_id],
                |row| row.get(0),
            )?;
            if !office_exists {
                return Err(FeeCatalogError::UnknownOffice.into());
            }
            match allowed_fee_schedule_id {
                Some(schedule_id) => {
                    let schedule_exists: bool = db.conn().query_row(
                        "SELECT EXISTS(SELECT 1 FROM fee_schedule WHERE id = ?1)",
                        [schedule_id],
                        |row| row.get(0),
                    )?;
                    if !schedule_exists {
                        return Err(FeeCatalogError::UnknownFeeSchedule.into());
                    }
                    db.conn().execute(
                        "INSERT INTO insurance_plan_office_fee_schedule \
                         (insurance_plan_id, office_id, allowed_fee_schedule_id) \
                         VALUES (?1, ?2, ?3) \
                         ON CONFLICT(insurance_plan_id, office_id) \
                         DO UPDATE SET allowed_fee_schedule_id = excluded.allowed_fee_schedule_id",
                        params![insurance_plan_id, office_id, schedule_id],
                    )?;
                }
                None => {
                    db.conn().execute(
                        "DELETE FROM insurance_plan_office_fee_schedule \
                         WHERE insurance_plan_id = ?1 AND office_id = ?2",
                        params![insurance_plan_id, office_id],
                    )?;
                }
            }
            commands::audit_success(
                db,
                request,
                SET_PLAN_OFFICE_FEE_SCHEDULE,
                PLAN_OFFICE_FEE_SCHEDULE_TABLE,
                &target,
                None,
                command_id,
            )?;
            Ok(target.clone())
        },
    )?;
    Ok(
        allowed_fee_schedule_id.map(|schedule_id| PlanOfficeFeeSchedule {
            insurance_plan_id: insurance_plan_id.to_string(),
            office_id: office_id.to_string(),
            allowed_fee_schedule_id: schedule_id.to_string(),
        }),
    )
}

pub(crate) fn resolve_plan_allowed_fee_schedule_id(
    db: &Db,
    insurance_plan_id: &str,
    office_id: &str,
    fallback: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    let override_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT allowed_fee_schedule_id \
             FROM insurance_plan_office_fee_schedule \
             WHERE insurance_plan_id = ?1 AND office_id = ?2",
            params![insurance_plan_id, office_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(override_id.or_else(|| fallback.map(str::to_string)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewDhmoPlan<'a> {
    pub carrier_name: &'a str,
    pub plan_name: &'a str,
    pub monthly_capitation_cents: i64,
    pub fee_schedule_id: &'a str,
}

pub fn create_dhmo_plan(
    db: &Db,
    request: &CommandRequest,
    new: &NewDhmoPlan,
) -> Result<PlanListing, CommandError> {
    let plan_id = commands::run_refusable(
        db,
        CREATE_DHMO_PLAN,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let plan_id = write_dhmo_plan(db, new)?;
            commands::audit_success(
                db,
                request,
                CREATE_DHMO_PLAN,
                INSURANCE_PLAN_TABLE,
                &plan_id,
                None,
                command_id,
            )?;
            Ok(plan_id)
        },
    )?;
    read_plan_listing(db, &plan_id).map_err(CommandError::Database)
}

fn write_dhmo_plan(db: &Db, new: &NewDhmoPlan) -> Result<String, CommandError> {
    let carrier_name = new.carrier_name.trim();
    if carrier_name.is_empty() {
        return Err(FeeCatalogError::CarrierNameRequired.into());
    }
    let plan_name = new.plan_name.trim();
    if plan_name.is_empty() {
        return Err(FeeCatalogError::PlanNameRequired.into());
    }
    if new.monthly_capitation_cents < 0 {
        return Err(FeeCatalogError::NegativeCapitation.into());
    }
    let practice_id = local_time::the_practice_id(db)?;
    require_active_schedule(db, &practice_id, new.fee_schedule_id)?;
    let existing_carrier: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM carrier WHERE practice_id = ?1 AND name = ?2 COLLATE NOCASE",
            params![&practice_id, carrier_name],
            |row| row.get(0),
        )
        .optional()?;
    let carrier_id = match existing_carrier {
        Some(id) => id,
        None => {
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
                params![&id, &practice_id, carrier_name],
            )?;
            id
        }
    };
    let plan_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
          annual_max_kind, plan_kind, monthly_capitation_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'amount', 0, 'percent', 0, 'unlimited', ?6, ?7)",
        params![
            &plan_id,
            &practice_id,
            &carrier_id,
            plan_name,
            new.fee_schedule_id,
            PlanKind::Dhmo.as_str(),
            new.monthly_capitation_cents,
        ],
    )?;
    Ok(plan_id)
}

fn read_plan_listing(db: &Db, plan_id: &str) -> rusqlite::Result<PlanListing> {
    db.conn().query_row(
        "SELECT insurance_plan.id, insurance_plan.name, carrier.id, carrier.name, \
                insurance_plan.is_medicaid, insurance_plan.plan_kind, \
                insurance_plan.monthly_capitation_cents \
         FROM insurance_plan JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         WHERE insurance_plan.id = ?1",
        [plan_id],
        |row| {
            let kind: String = row.get(5)?;
            Ok(PlanListing {
                insurance_plan_id: row.get(0)?,
                name: row.get(1)?,
                carrier_id: row.get(2)?,
                carrier_name: row.get(3)?,
                is_medicaid: row.get::<_, i64>(4)? == 1,
                plan_kind: PlanKind::parse(&kind).ok_or(rusqlite::Error::InvalidQuery)?,
                monthly_capitation_cents: row.get(6)?,
            })
        },
    )
}

pub fn set_fee(db: &Db, request: &CommandRequest, new: &NewFee) -> Result<i64, CommandError> {
    let id_text = commands::run_refusable(
        db,
        SET_FEE,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let id = write_fee(db, new)?;
            let id_text = id.to_string();
            commands::audit_success(db, request, SET_FEE, FEE_TABLE, &id_text, None, command_id)?;
            Ok(id_text)
        },
    )?;
    id_text
        .parse::<i64>()
        .map_err(|_| CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn load_fee_schedules(db: &Db) -> Result<Vec<FeeScheduleSummary>, CommandError> {
    let practice_id = local_time::the_practice_id(db)?;
    let mut statement = db.conn().prepare(
        "SELECT id, name FROM fee_schedule \
         WHERE practice_id = ?1 AND is_hidden = 0 \
         ORDER BY name, id",
    )?;
    let schedules = statement
        .query_map([practice_id], |row| {
            Ok(FeeScheduleSummary {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(schedules)
}

fn write_fee(db: &Db, new: &NewFee) -> Result<i64, CommandError> {
    let practice_id = local_time::the_practice_id(db)?;
    require_active_schedule(db, &practice_id, new.fee_schedule_id)?;
    require_procedure_code(db, &practice_id, new.procedure_code_id)?;
    if new.amount_cents < 0 {
        return Err(FeeCatalogError::NegativeFee.into());
    }
    if let Some(office_id) = new.office_id {
        require_office(db, &practice_id, office_id)?;
    }
    if let Some(provider_id) = new.provider_id {
        require_provider(db, &practice_id, provider_id)?;
    }
    let id: i64 = db.conn().query_row(
        "INSERT INTO fee \
         (fee_schedule_id, procedure_code_id, office_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (fee_schedule_id, procedure_code_id, COALESCE(office_id, ''), COALESCE(provider_id, ''), effective_from) \
         DO UPDATE SET amount_cents = excluded.amount_cents \
         RETURNING id",
        params![
            new.fee_schedule_id,
            new.procedure_code_id,
            new.office_id,
            new.provider_id,
            SqlDate(new.effective_from),
            new.amount_cents,
        ],
        |row| row.get(0),
    )?;
    Ok(id)
}

fn require_active_schedule(
    db: &Db,
    practice_id: &str,
    fee_schedule_id: &str,
) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT is_hidden FROM fee_schedule WHERE id = ?1 AND practice_id = ?2",
            [fee_schedule_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found != Some(0) {
        return Err(FeeCatalogError::UnknownFeeSchedule.into());
    }
    Ok(())
}

fn require_procedure_code(
    db: &Db,
    practice_id: &str,
    procedure_code_id: &str,
) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM procedurecode WHERE id = ?1 AND practice_id = ?2",
            [procedure_code_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(FeeCatalogError::UnknownProcedureCode.into());
    }
    Ok(())
}

fn require_office(db: &Db, practice_id: &str, office_id: &str) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM office WHERE id = ?1 AND practice_id = ?2",
            [office_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(FeeCatalogError::UnknownOffice.into());
    }
    Ok(())
}

fn require_provider(db: &Db, practice_id: &str, provider_id: &str) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM provider WHERE id = ?1 AND practice_id = ?2",
            [provider_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(FeeCatalogError::UnknownProvider.into());
    }
    Ok(())
}

fn require_insurance_plan(
    db: &Db,
    practice_id: &str,
    insurance_plan_id: &str,
) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM insurance_plan WHERE id = ?1 AND practice_id = ?2",
            [insurance_plan_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(FeeCatalogError::UnknownInsurancePlan.into());
    }
    Ok(())
}

fn write_provider_plan_network(
    db: &Db,
    provider_id: &str,
    insurance_plan_id: &str,
    in_network: bool,
) -> Result<(), CommandError> {
    let practice_id = local_time::the_practice_id(db)?;
    require_provider(db, &practice_id, provider_id)?;
    require_insurance_plan(db, &practice_id, insurance_plan_id)?;
    db.conn().execute(
        "INSERT INTO provider_plan_network (provider_id, insurance_plan_id, in_network) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT (provider_id, insurance_plan_id) \
         DO UPDATE SET in_network = excluded.in_network",
        params![provider_id, insurance_plan_id, i64::from(in_network)],
    )?;
    Ok(())
}

fn load_provider_plan_networks(db: &Db) -> Result<ProviderPlanNetworks, CommandError> {
    let practice_id = local_time::the_practice_id(db)?;
    let today = local_time::the_practice_today(db)?;
    let mut provider_stmt = db.conn().prepare(
        "SELECT id, name, provider_role FROM provider \
         WHERE practice_id = ?1 AND (terminated_on IS NULL OR terminated_on >= ?2) \
         ORDER BY name, id",
    )?;
    let providers = provider_stmt
        .query_map(params![&practice_id, SqlDate(today)], |row| {
            Ok(NetworkProvider {
                id: row.get(0)?,
                name: row.get(1)?,
                role: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut plan_stmt = db.conn().prepare(
        "SELECT plan.id, carrier.name, plan.name, plan.allowed_fee_schedule_id \
         FROM insurance_plan plan \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE plan.practice_id = ?1 \
         ORDER BY carrier.name, plan.name, plan.id",
    )?;
    let raw_plans = plan_stmt
        .query_map([&practice_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut network_stmt = db.conn().prepare(
        "SELECT ppn.provider_id, ppn.insurance_plan_id, ppn.in_network \
         FROM provider_plan_network ppn \
         JOIN insurance_plan plan ON plan.id = ppn.insurance_plan_id \
         WHERE plan.practice_id = ?1",
    )?;
    let network_overrides: BTreeMap<(String, String), bool> = network_stmt
        .query_map([&practice_id], |row| {
            Ok((
                (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                row.get::<_, i64>(2)? != 0,
            ))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    let mut statuses = Vec::with_capacity(providers.len() * raw_plans.len());
    for provider in &providers {
        for (plan_id, _, _, allowed_schedule) in &raw_plans {
            let in_network = allowed_schedule.is_some()
                && network_overrides
                    .get(&(provider.id.clone(), plan_id.clone()))
                    .copied()
                    .unwrap_or(true);
            statuses.push(ProviderPlanNetworkStatus {
                provider_id: provider.id.clone(),
                insurance_plan_id: plan_id.clone(),
                in_network,
            });
        }
    }
    let plans = raw_plans
        .into_iter()
        .map(
            |(insurance_plan_id, carrier_name, plan_name, allowed)| NetworkPlan {
                insurance_plan_id,
                carrier_name,
                plan_name,
                has_allowed_schedule: allowed.is_some(),
            },
        )
        .collect();
    Ok(ProviderPlanNetworks {
        providers,
        plans,
        statuses,
    })
}

pub(crate) fn provider_is_in_network(
    db: &Db,
    provider_id: &str,
    insurance_plan_id: &str,
    allowed_fee_schedule_id: Option<&str>,
) -> rusqlite::Result<bool> {
    if allowed_fee_schedule_id.is_none() {
        return Ok(false);
    }
    if provider_id == NO_PROVIDER {
        return Ok(true);
    }
    let mut statement = db.conn().prepare_cached(
        "SELECT in_network FROM provider_plan_network \
         WHERE provider_id = ?1 AND insurance_plan_id = ?2",
    )?;
    let stored: Option<i64> = statement
        .query_row(params![provider_id, insurance_plan_id], |row| row.get(0))
        .optional()?;
    Ok(stored.is_none_or(|flag| flag != 0))
}

pub(crate) fn plan_display_name(carrier_name: &str, plan_name: &str) -> String {
    if plan_name.starts_with(carrier_name) {
        plan_name.to_string()
    } else {
        format!("{carrier_name} {plan_name}")
    }
}

pub fn chosen_fee_schedule(
    db: &Db,
    chart_id: &str,
    provider_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(chart.fee_schedule_override_id, \
                (SELECT plan.fee_schedule_id FROM coverage \
                 JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
                 WHERE coverage.chart_id = chart.id AND coverage.ordinal = 'primary' \
                   AND plan.plan_kind <> 'dhmo' \
                   AND coverage.effective_from <= ?3 \
                   AND (coverage.effective_to IS NULL OR ?3 < coverage.effective_to)), \
                provider.fee_schedule_id, practice.default_fee_schedule_id) \
         FROM chart \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN practice ON practice.id = patient.practice_id \
         LEFT JOIN provider ON provider.id = ?2 \
         WHERE chart.id = ?1",
    )?;
    let chosen: Option<Option<String>> = statement
        .query_row(
            params![chart_id, provider_id, SqlDate(service_date)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(chosen.flatten())
}

pub(crate) fn plan_item_fee_cents(
    db: &Db,
    chart_id: &str,
    procedure_code_id: &str,
    office_id: &str,
    coverage_date: NaiveDate,
    fee_date: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    plan_item_fee_cents_for(
        db,
        chart_id,
        NO_PROVIDER,
        procedure_code_id,
        office_id,
        coverage_date,
        fee_date,
    )
}

pub(crate) fn plan_item_fee_cents_for(
    db: &Db,
    chart_id: &str,
    provider_id: &str,
    procedure_code_id: &str,
    office_id: &str,
    coverage_date: NaiveDate,
    fee_date: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    chosen_fee_cents_on(
        db,
        chart_id,
        provider_id,
        procedure_code_id,
        office_id,
        coverage_date,
        fee_date,
    )
}

pub(crate) fn chosen_fee_schedule_in_office(
    db: &Db,
    chart_id: &str,
    provider_id: &str,
    office_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<String>> {
    let chosen: Option<Option<String>> = db
        .conn()
        .query_row(
            "SELECT COALESCE(chart.fee_schedule_override_id, \
                    (SELECT plan.fee_schedule_id FROM coverage \
                     JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
                     WHERE coverage.chart_id = chart.id AND coverage.ordinal = 'primary' \
                       AND plan.plan_kind <> 'dhmo' \
                       AND coverage.effective_from <= ?3 \
                       AND (coverage.effective_to IS NULL OR ?3 < coverage.effective_to)), \
                    provider.fee_schedule_id, office.default_fee_schedule_id, \
                    practice.default_fee_schedule_id) \
             FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN practice ON practice.id = patient.practice_id \
             LEFT JOIN provider ON provider.id = ?2 \
             LEFT JOIN office ON office.id = ?4 \
             WHERE chart.id = ?1",
            params![chart_id, provider_id, SqlDate(service_date), office_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(chosen.flatten())
}

pub(crate) fn chosen_fee_cents_on(
    db: &Db,
    chart_id: &str,
    provider_id: &str,
    procedure_code_id: &str,
    office_id: &str,
    coverage_date: NaiveDate,
    fee_date: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    let Some(schedule) =
        chosen_fee_schedule_in_office(db, chart_id, provider_id, office_id, coverage_date)?
    else {
        return Ok(None);
    };
    let Some(base_fee) = find_fee_cents(
        db,
        &schedule,
        procedure_code_id,
        office_id,
        provider_id,
        fee_date,
    )?
    else {
        return Ok(None);
    };
    let contracted = in_network_allowed_fee_cents(
        db,
        chart_id,
        provider_id,
        procedure_code_id,
        office_id,
        coverage_date,
        fee_date,
    )?;
    Ok(Some(
        contracted.map_or(base_fee, |allowed| base_fee.max(allowed)),
    ))
}

fn in_network_allowed_fee_cents(
    db: &Db,
    chart_id: &str,
    provider_id: &str,
    procedure_code_id: &str,
    office_id: &str,
    coverage_date: NaiveDate,
    fee_date: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT plan.id, plan.allowed_fee_schedule_id \
         FROM chart \
         JOIN coverage ON coverage.chart_id = chart.id \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         WHERE chart.id = ?1 \
           AND chart.fee_schedule_override_id IS NULL \
           AND plan.fee_schedule_id IS NULL \
           AND plan.plan_kind <> 'dhmo' \
           AND coverage.ordinal = 'primary' \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to)",
    )?;
    let row: Option<(String, Option<String>)> = statement
        .query_row(params![chart_id, SqlDate(coverage_date)], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    let Some((plan_id, fallback_allowed)) = row else {
        return Ok(None);
    };
    let Some(allowed_schedule_id) =
        resolve_plan_allowed_fee_schedule_id(db, &plan_id, office_id, fallback_allowed.as_deref())?
    else {
        return Ok(None);
    };
    if !provider_is_in_network(db, provider_id, &plan_id, Some(&allowed_schedule_id))? {
        return Ok(None);
    }
    find_fee_cents(
        db,
        &allowed_schedule_id,
        procedure_code_id,
        office_id,
        provider_id,
        fee_date,
    )
}

pub fn find_fee_cents(
    db: &Db,
    fee_schedule_id: &str,
    procedure_code_id: &str,
    office_id: &str,
    provider_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    if is_hidden(db, fee_schedule_id)? {
        return Ok(None);
    }
    let search_order = [
        (Some(office_id), Some(provider_id)),
        (None, Some(provider_id)),
        (Some(office_id), None),
        (None, None),
    ];
    for (office, provider) in search_order {
        if let Some(amount_cents) = latest_fee(
            db,
            fee_schedule_id,
            procedure_code_id,
            office,
            provider,
            service_date,
        )? {
            return Ok(amount_cents);
        }
    }
    Ok(None)
}

fn is_hidden(db: &Db, fee_schedule_id: &str) -> rusqlite::Result<bool> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT is_hidden FROM fee_schedule WHERE id = ?1")?;
    let is_hidden: Option<i64> = statement
        .query_row([fee_schedule_id], |row| row.get(0))
        .optional()?;
    Ok(is_hidden != Some(0))
}

fn latest_fee(
    db: &Db,
    fee_schedule_id: &str,
    procedure_code_id: &str,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<Option<i64>>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT amount_cents FROM fee \
         WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2 \
           AND office_id IS ?3 AND provider_id IS ?4 AND effective_from <= ?5 \
         ORDER BY effective_from DESC LIMIT 1",
    )?;
    statement
        .query_row(
            params![
                fee_schedule_id,
                procedure_code_id,
                office_id,
                provider_id,
                SqlDate(service_date)
            ],
            |row| row.get(0),
        )
        .optional()
}
