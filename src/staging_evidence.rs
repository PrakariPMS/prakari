use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_state::{self, EntryId, Presence};
use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::parse_date;
use crate::db::Db;
use crate::finding_types::MissingReason;
use crate::perio::{self, FIRST_TOOTH, LAST_TOOTH, PerioExamProjection, PerioGrade, PerioSite};
use crate::permissions::{Access, Permission};

const STAGING_EVIDENCE: &str = "staging_evidence";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const ACTIVE_FLAG: &str = "active";
const TOBACCO_FLAG: &str = "tobacco";
const DIABETES_FLAG: &str = "diabetes";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorstAttachment {
    pub cal_mm: i16,
    pub tooth: u8,
    pub site: PerioSite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostTooth {
    pub tooth: u8,
    pub reason: Option<MissingReason>,
    pub finding_id: Option<String>,
    pub procedure_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToothLoss {
    pub periodontal: Vec<LostTooth>,
    pub cause_not_recorded: Vec<LostTooth>,
    pub not_counted: Vec<LostTooth>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagingEvidence {
    pub exam_id: String,
    pub exam_on: String,
    pub worst_attachment: Option<WorstAttachment>,
    pub bone_loss_pct: Option<u8>,
    pub tooth_loss: ToothLoss,
    pub tobacco: Option<String>,
    pub diabetes: Option<String>,
    pub stage: Option<u8>,
    pub grade: Option<PerioGrade>,
}

enum LossGroup {
    Periodontal,
    CauseNotRecorded,
    NotCounted,
}

fn loss_group(reason: Option<MissingReason>) -> LossGroup {
    match reason {
        Some(MissingReason::Periodontal) => LossGroup::Periodontal,
        None | Some(MissingReason::Unknown | MissingReason::Extracted) => {
            LossGroup::CauseNotRecorded
        }
        Some(
            MissingReason::Congenital
            | MissingReason::Exfoliated
            | MissingReason::Caries
            | MissingReason::Trauma
            | MissingReason::Other,
        ) => LossGroup::NotCounted,
    }
}

pub fn staging_evidence(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Option<StagingEvidence>, CommandError> {
    commands::read(
        db,
        reader,
        STAGING_EVIDENCE,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| evidence_of_latest_exam(db, chart_id),
    )
}

fn evidence_of_latest_exam(
    db: &Db,
    chart_id: &str,
) -> Result<Option<StagingEvidence>, ClinicalError> {
    let Some(exam) = perio::latest_exam(db, chart_id)? else {
        return Ok(None);
    };
    let exam_on = parse_date(&exam.exam_on).ok_or(ClinicalError::UnknownPerioExam)?;
    Ok(Some(StagingEvidence {
        worst_attachment: worst_attachment(&exam),
        bone_loss_pct: exam.bone_loss_pct,
        tooth_loss: tooth_loss(db, chart_id, exam_on)?,
        tobacco: active_flag_detail(db, chart_id, TOBACCO_FLAG)?,
        diabetes: active_flag_detail(db, chart_id, DIABETES_FLAG)?,
        stage: exam.stage,
        grade: exam.grade,
        exam_id: exam.id,
        exam_on: exam.exam_on,
    }))
}

fn worst_attachment(exam: &PerioExamProjection) -> Option<WorstAttachment> {
    exam.sites
        .iter()
        .filter_map(|reading| {
            reading.cal_mm().map(|cal_mm| WorstAttachment {
                cal_mm,
                tooth: reading.tooth,
                site: reading.site,
            })
        })
        .min_by_key(|worst| (std::cmp::Reverse(worst.cal_mm), worst.tooth, worst.site))
}

fn tooth_loss(db: &Db, chart_id: &str, exam_on: NaiveDate) -> Result<ToothLoss, ClinicalError> {
    let state = chart_state::computed_chart_state(db, chart_id, exam_on, None)?;
    let mut loss = ToothLoss::default();
    for tooth in FIRST_TOOTH..=LAST_TOOTH {
        let Some(tooth_state) = state.tooth(&tooth.to_string()) else {
            continue;
        };
        let Presence::Missing { reason } = tooth_state.presence else {
            continue;
        };
        let lost = LostTooth {
            tooth,
            reason,
            finding_id: match &tooth_state.presence_set_by {
                Some(EntryId::Finding(id)) => Some(id.clone()),
                _ => None,
            },
            procedure_id: match &tooth_state.presence_set_by {
                Some(EntryId::Procedure(id)) => Some(id.clone()),
                _ => None,
            },
        };
        match loss_group(reason) {
            LossGroup::Periodontal => loss.periodontal.push(lost),
            LossGroup::CauseNotRecorded => loss.cause_not_recorded.push(lost),
            LossGroup::NotCounted => loss.not_counted.push(lost),
        }
    }
    Ok(loss)
}

fn active_flag_detail(db: &Db, chart_id: &str, flag: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT detail FROM risk_flag WHERE chart_id = ?1 AND flag = ?2 AND status = ?3",
            params![chart_id, flag, ACTIVE_FLAG],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
}
