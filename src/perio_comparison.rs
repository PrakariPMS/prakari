use std::collections::BTreeMap;

use serde::Serialize;
use ts_rs::TS;

use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::parse_date;
use crate::db::Db;
use crate::perio::{
    self, DisplayedSite, PerioExamProjection, PerioSite, PreviousExamRule, ToothKind, ValueOrigin,
};
use crate::permissions::{Access, Permission};

const COMPARE_PERIO_EXAM: &str = "compare_perio_exam";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PerioDepthStatePayload")]
pub enum DepthState {
    Measured,
    Under,
    Carried,
    NotRecorded,
    ToothAbsent,
    ToothDiffers,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparedSite {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub depth_state: DepthState,
    pub previous_depth_mm: Option<u8>,
    pub previous_depth_state: DepthState,
    pub change_mm: Option<i16>,
    pub cal_mm: Option<i16>,
    pub previous_cal_mm: Option<i16>,
    pub cal_change_mm: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparedExam {
    pub exam_id: String,
    pub exam_on: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ComparisonCounts {
    pub sites_eligible: u32,
    pub compared: u32,
    pub deeper: u32,
    pub shallower: u32,
    pub unchanged: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparedTooth {
    pub tooth: u8,
    pub compared: u32,
    pub mean_change_tenths: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioComparison {
    pub chart_id: String,
    pub exam_id: String,
    pub exam_on: String,
    pub previous: Option<ComparedExam>,
    pub counts: ComparisonCounts,
    pub sites: Vec<ComparedSite>,
    pub teeth: Vec<ComparedTooth>,
}

pub fn compare_perio_exam(
    db: &Db,
    reader: &Reader,
    exam_id: &str,
) -> Result<Option<PerioComparison>, CommandError> {
    commands::read(
        db,
        reader,
        COMPARE_PERIO_EXAM,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: perio::PERIO_EXAM_TABLE,
            id: exam_id,
        },
        |db| comparison_of(db, exam_id),
    )
}

fn comparison_of(db: &Db, exam_id: &str) -> Result<Option<PerioComparison>, ClinicalError> {
    let Some(exam) = perio::load_exam(db, exam_id)? else {
        return Ok(None);
    };
    let exam_on = parse_date(&exam.exam_on).ok_or(ClinicalError::UnknownPerioExam)?;
    let previous =
        perio::previous_measured_exam(db, &exam.chart_id, exam_on, PreviousExamRule::Comparison)?
            .map(|previous| perio::load_exam(db, &previous)?.ok_or(ClinicalError::UnknownPerioExam))
            .transpose()?;
    let sites = match &previous {
        Some(previous) => compared_sites(db, &exam, previous)?,
        None => Vec::new(),
    };
    let teeth = teeth_of(&sites);
    Ok(Some(PerioComparison {
        counts: counts_of(&sites),
        previous: previous.map(|previous| ComparedExam {
            exam_id: previous.id,
            exam_on: previous.exam_on,
        }),
        chart_id: exam.chart_id,
        exam_id: exam.id,
        exam_on: exam.exam_on,
        sites,
        teeth,
    }))
}

struct SideDepth {
    depth_mm: Option<u8>,
    state: DepthState,
    cal_mm: Option<i16>,
}

fn side_depth(displayed: Option<&DisplayedSite>) -> SideDepth {
    let Some(displayed) = displayed else {
        return SideDepth {
            depth_mm: None,
            state: DepthState::NotRecorded,
            cal_mm: None,
        };
    };
    let recorded = displayed.depth_mm.is_some() || displayed.under_threshold;
    let cal = (!displayed.cal_inconsistent)
        .then_some(displayed.cal_mm)
        .flatten();
    match (recorded, displayed.depth_provenance) {
        (false, _) => SideDepth {
            depth_mm: None,
            state: DepthState::NotRecorded,
            cal_mm: None,
        },
        (true, ValueOrigin::Carried) => SideDepth {
            depth_mm: displayed.depth_mm,
            state: DepthState::Carried,
            cal_mm: None,
        },
        (true, ValueOrigin::Measured) if displayed.under_threshold => SideDepth {
            depth_mm: None,
            state: DepthState::Under,
            cal_mm: None,
        },
        (true, ValueOrigin::Measured) => SideDepth {
            depth_mm: displayed.depth_mm,
            state: DepthState::Measured,
            cal_mm: cal,
        },
    }
}

fn compared_sites(
    db: &Db,
    shown: &PerioExamProjection,
    previous: &PerioExamProjection,
) -> Result<Vec<ComparedSite>, ClinicalError> {
    let shown_teeth = readable_teeth_of(db, shown)?;
    let previous_teeth = readable_teeth_of(db, previous)?;
    let shown_sites = displayed_by_place(shown);
    let previous_sites = displayed_by_place(previous);
    let mut compared = Vec::new();
    for (tooth, kind) in shown_teeth {
        for site in PerioSite::ALL {
            let depth = side_depth(shown_sites.get(&(tooth, site)));
            let before = match previous_teeth.get(&tooth) {
                None => SideDepth {
                    depth_mm: None,
                    state: DepthState::ToothAbsent,
                    cal_mm: None,
                },
                Some(previous_kind) if *previous_kind != kind => SideDepth {
                    depth_mm: None,
                    state: DepthState::ToothDiffers,
                    cal_mm: None,
                },
                Some(_) => side_depth(previous_sites.get(&(tooth, site))),
            };
            let change_mm = match (depth.state, before.state, depth.depth_mm, before.depth_mm) {
                (DepthState::Measured, DepthState::Measured, Some(now), Some(then)) => {
                    Some(i16::from(now) - i16::from(then))
                }
                _ => None,
            };
            let cal_change_mm = match (depth.cal_mm, before.cal_mm) {
                (Some(now), Some(then)) => Some(now - then),
                _ => None,
            };
            compared.push(ComparedSite {
                tooth,
                site,
                depth_mm: depth.depth_mm,
                depth_state: depth.state,
                previous_depth_mm: before.depth_mm,
                previous_depth_state: before.state,
                change_mm,
                cal_mm: depth.cal_mm,
                previous_cal_mm: before.cal_mm,
                cal_change_mm,
            });
        }
    }
    Ok(compared)
}

fn readable_teeth_of(
    db: &Db,
    exam: &PerioExamProjection,
) -> Result<BTreeMap<u8, ToothKind>, ClinicalError> {
    let exam_on = parse_date(&exam.exam_on).ok_or(ClinicalError::UnknownPerioExam)?;
    perio::readable_teeth(db, &exam.chart_id, exam_on)
}

fn displayed_by_place(exam: &PerioExamProjection) -> BTreeMap<(u8, PerioSite), DisplayedSite> {
    exam.displayed_sites()
        .into_iter()
        .map(|displayed| ((displayed.tooth, displayed.site), displayed))
        .collect()
}

fn counts_of(sites: &[ComparedSite]) -> ComparisonCounts {
    let changes = || sites.iter().filter_map(|site| site.change_mm);
    ComparisonCounts {
        sites_eligible: sites.len() as u32,
        compared: changes().count() as u32,
        deeper: changes().filter(|change| *change > 0).count() as u32,
        shallower: changes().filter(|change| *change < 0).count() as u32,
        unchanged: changes().filter(|change| *change == 0).count() as u32,
    }
}

fn teeth_of(sites: &[ComparedSite]) -> Vec<ComparedTooth> {
    let mut by_tooth: BTreeMap<u8, (u32, i32)> = BTreeMap::new();
    for site in sites {
        let totals = by_tooth.entry(site.tooth).or_insert((0, 0));
        if let Some(change) = site.change_mm {
            totals.0 += 1;
            totals.1 += i32::from(change);
        }
    }
    by_tooth
        .into_iter()
        .map(|(tooth, (compared, sum_mm))| ComparedTooth {
            tooth,
            compared,
            mean_change_tenths: mean_change_tenths(sum_mm, compared),
        })
        .collect()
}

fn mean_change_tenths(sum_mm: i32, compared: u32) -> Option<i32> {
    if compared == 0 {
        return None;
    }
    let rounded = div_half_away_from_zero(i64::from(sum_mm) * 10, i64::from(compared));
    i32::try_from(rounded).ok()
}

fn div_half_away_from_zero(numerator: i64, divisor: i64) -> i64 {
    let quotient = numerator / divisor;
    let remainder = numerator % divisor;
    let half_or_more = remainder.unsigned_abs().saturating_mul(2) >= divisor.unsigned_abs();
    if !half_or_more {
        return quotient;
    }
    if numerator < 0 {
        quotient - 1
    } else {
        quotient + 1
    }
}
