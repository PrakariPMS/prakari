use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

pub const SRP_MIN_CAL_MM: i16 = 4;
pub const SRP_MIN_TEETH_PER_QUADRANT: usize = 4;
pub const SRP_CODE: &str = "D4341";
pub const PERIO_MAINTENANCE_CODE: &str = "D4910";
pub const ADULT_PROPHY_CODE: &str = "D1110";
pub const DEFAULT_SRP_MAINTENANCE_WAIT_WEEKS: i64 = 8;
pub const PERIO_RECALL_DEFAULT_MONTHS: i64 = 3;
pub const PROPHY_RECALL_DEFAULT_MONTHS: i64 = 6;
pub const PROPHY_ACTIVE_PERIO_WARNING: &str = "Patient has active periodontal diagnosis / SRP history — consider D4910 (periodontal maintenance) instead of D1110.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum PerioQuadrant {
    UR,
    UL,
    LL,
    LR,
}

impl PerioQuadrant {
    pub const ALL: [PerioQuadrant; 4] = [
        PerioQuadrant::UR,
        PerioQuadrant::UL,
        PerioQuadrant::LL,
        PerioQuadrant::LR,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            PerioQuadrant::UR => "UR",
            PerioQuadrant::UL => "UL",
            PerioQuadrant::LL => "LL",
            PerioQuadrant::LR => "LR",
        }
    }

    pub const fn anatomical_region(self) -> &'static str {
        match self {
            PerioQuadrant::UR => "upper_right",
            PerioQuadrant::UL => "upper_left",
            PerioQuadrant::LL => "lower_left",
            PerioQuadrant::LR => "lower_right",
        }
    }

    pub const fn of_tooth(tooth: u8) -> Option<PerioQuadrant> {
        match tooth {
            1..=8 => Some(PerioQuadrant::UR),
            9..=16 => Some(PerioQuadrant::UL),
            17..=24 => Some(PerioQuadrant::LL),
            25..=32 => Some(PerioQuadrant::LR),
            _ => None,
        }
    }

    pub fn parse(text: &str) -> Option<PerioQuadrant> {
        match text {
            "UR" | "ur" | "Q1" | "q1" | "upper_right" => Some(PerioQuadrant::UR),
            "UL" | "ul" | "Q2" | "q2" | "upper_left" => Some(PerioQuadrant::UL),
            "LL" | "ll" | "Q3" | "q3" | "lower_left" => Some(PerioQuadrant::LL),
            "LR" | "lr" | "Q4" | "q4" | "lower_right" => Some(PerioQuadrant::LR),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasuredCalSite {
    pub tooth: u8,
    pub cal_mm: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrpQuadrantProposal {
    pub quadrant: PerioQuadrant,
    pub qualifying_teeth: Vec<u8>,
}

pub fn srp_quadrant_proposals(sites: &[MeasuredCalSite]) -> Vec<SrpQuadrantProposal> {
    let mut teeth_by_quadrant: [BTreeSet<u8>; 4] = [
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
    ];
    for site in sites {
        if site.cal_mm < SRP_MIN_CAL_MM {
            continue;
        }
        let Some(quadrant) = PerioQuadrant::of_tooth(site.tooth) else {
            continue;
        };
        let index = match quadrant {
            PerioQuadrant::UR => 0,
            PerioQuadrant::UL => 1,
            PerioQuadrant::LL => 2,
            PerioQuadrant::LR => 3,
        };
        teeth_by_quadrant[index].insert(site.tooth);
    }
    PerioQuadrant::ALL
        .into_iter()
        .zip(teeth_by_quadrant)
        .filter_map(|(quadrant, teeth)| {
            (teeth.len() >= SRP_MIN_TEETH_PER_QUADRANT).then(|| SrpQuadrantProposal {
                quadrant,
                qualifying_teeth: teeth.into_iter().collect(),
            })
        })
        .collect()
}

pub fn is_srp_code(code: &str, history_kind: Option<&str>) -> bool {
    history_kind == Some("srp")
        || code.eq_ignore_ascii_case("D4341")
        || code.eq_ignore_ascii_case("D4342")
        || code.eq_ignore_ascii_case("DEMO-SCAL")
}

pub fn is_adult_prophy_code(code: &str, history_kind: Option<&str>) -> bool {
    if code.eq_ignore_ascii_case("D1120") {
        return false;
    }
    code.eq_ignore_ascii_case(ADULT_PROPHY_CODE)
        || code.eq_ignore_ascii_case("DEMO-PROPHY")
        || history_kind == Some("prophy")
}

pub fn is_perio_maintenance_code(code: &str) -> bool {
    code.eq_ignore_ascii_case(PERIO_MAINTENANCE_CODE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerioMaintenanceContext {
    pub active_perio_diagnosis: bool,
    pub latest_srp_on: Option<NaiveDate>,
    pub wait_weeks: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioMaintenanceAdvice {
    pub active_perio: bool,
    pub recommended_code: Option<&'static str>,
    pub latest_srp_on: Option<NaiveDate>,
    pub maintenance_payable_on: Option<NaiveDate>,
    pub wait_weeks: i64,
    pub recall_default_months: i64,
}

pub fn maintenance_payable_on(latest_srp_on: NaiveDate, wait_weeks: i64) -> NaiveDate {
    latest_srp_on + Duration::days(wait_weeks.max(0).saturating_mul(7))
}

pub fn evaluate_perio_maintenance(context: &PerioMaintenanceContext) -> PerioMaintenanceAdvice {
    let active_perio = context.active_perio_diagnosis || context.latest_srp_on.is_some();
    let wait_weeks = context.wait_weeks.max(0);
    PerioMaintenanceAdvice {
        active_perio,
        recommended_code: active_perio.then_some(PERIO_MAINTENANCE_CODE),
        latest_srp_on: context.latest_srp_on,
        maintenance_payable_on: context
            .latest_srp_on
            .map(|srp_on| maintenance_payable_on(srp_on, wait_weeks)),
        wait_weeks,
        recall_default_months: if active_perio {
            PERIO_RECALL_DEFAULT_MONTHS
        } else {
            PROPHY_RECALL_DEFAULT_MONTHS
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PerioProcedureWarning {
    ProphyWithActivePerio {
        message: String,
    },
    MaintenanceBeforePayerInterval {
        wait_weeks: i64,
        srp_on: NaiveDate,
        payable_on: NaiveDate,
        message: String,
    },
}

impl PerioProcedureWarning {
    pub fn message(&self) -> &str {
        match self {
            PerioProcedureWarning::ProphyWithActivePerio { message }
            | PerioProcedureWarning::MaintenanceBeforePayerInterval { message, .. } => message,
        }
    }
}

pub fn format_interval_warning(
    wait_weeks: i64,
    srp_on: NaiveDate,
    payable_on: NaiveDate,
) -> String {
    let unit = if wait_weeks == 1 { "week" } else { "weeks" };
    format!(
        "Payer requires at least {wait_weeks} {unit} between SRP ({srp_on}) and D4910; maintenance becomes payable on {payable_on}."
    )
}

pub fn procedure_perio_warnings(
    code: &str,
    history_kind: Option<&str>,
    service_date: NaiveDate,
    context: &PerioMaintenanceContext,
) -> Vec<PerioProcedureWarning> {
    let mut warnings = Vec::new();
    let active_perio = context.active_perio_diagnosis || context.latest_srp_on.is_some();
    if is_adult_prophy_code(code, history_kind) && active_perio {
        warnings.push(PerioProcedureWarning::ProphyWithActivePerio {
            message: String::from(PROPHY_ACTIVE_PERIO_WARNING),
        });
    }
    if is_perio_maintenance_code(code)
        && let Some(srp_on) = context.latest_srp_on
    {
        let wait_weeks = context.wait_weeks.max(0);
        let payable_on = maintenance_payable_on(srp_on, wait_weeks);
        if service_date < payable_on {
            warnings.push(PerioProcedureWarning::MaintenanceBeforePayerInterval {
                wait_weeks,
                srp_on,
                payable_on,
                message: format_interval_warning(wait_weeks, srp_on, payable_on),
            });
        }
    }
    warnings
}

pub fn format_stage_grade(stage: u8, grade: &str, diagnosed_on: &str) -> Option<String> {
    let numeral = match stage {
        1 => "I",
        2 => "II",
        3 => "III",
        4 => "IV",
        _ => return None,
    };
    Some(format!(
        "Periodontitis Stage {numeral} Grade {grade} · diagnosed {diagnosed_on}"
    ))
}
