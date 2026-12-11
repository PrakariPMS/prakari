use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::chart_events::{self, CreatedStream, NewEvent, StreamType, UndoableEvent};
use crate::chart_state::{self, Presence};
use crate::chart_summary;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::clinical::{
    self, AnatomicalTargetInput, CarryUndoCause, ClinicalError, SCHEMA_VERSION, patient_of_chart,
    writable_chart,
};
use crate::clinical_corrections::{UndoBlock, require_reason, undo_block};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, date_text, instant_text, parse_date};
use crate::db::Db;
use crate::documents::{self, DocumentError, DocumentKind, NewDocument};
use crate::ids::new_ulid;
use crate::local_time;
use crate::perio_rules::{
    self, DEFAULT_SRP_MAINTENANCE_WAIT_WEEKS, MeasuredCalSite, PerioMaintenanceContext,
    PerioQuadrant, SRP_CODE,
};
use crate::permissions::{self, Access, Original, Permission};
use crate::plans::{self, PlannedItem};
use crate::waitlist_policy;
use exam_lifecycle::{ExamContext, ExamEvent, ExamRefusal, ExamState};
use readings_lifecycle::{ReadingsEvent, ReadingsRefusal, ReadingsState};

pub const MAX_DEPTH_MM: u8 = 15;
pub const MAX_RECESSION_MM: i8 = 15;
pub const MIN_RECESSION_MM: i8 = -15;
pub const MAX_MGJ_MM: u8 = 15;
pub const FIRST_TOOTH: u8 = 1;
pub const LAST_TOOTH: u8 = 32;
pub const MAX_MOBILITY: u8 = 3;
pub const MAX_FURCATION: u8 = 3;
pub const MIN_BONE_LOSS_PCT: i64 = 0;
pub const MAX_BONE_LOSS_PCT: i64 = 100;
pub const FIRST_STAGE: u8 = 1;
pub const LAST_STAGE: u8 = 4;
pub const SURFACE_OBSERVATION_SCOPE: &str = "surface-level observation";
pub const EXPORT_MARGIN_CONVENTION: &str = "apical_positive";
pub const EXPORT_CAL_FORMULA: &str = "PD + GM; apical positive";

const UPPER_MOLAR_FURCATION_SITES: [PerioSite; 3] = [
    PerioSite::Buccal,
    PerioSite::MesioLingual,
    PerioSite::DistoLingual,
];
const LOWER_MOLAR_FURCATION_SITES: [PerioSite; 2] = [PerioSite::Buccal, PerioSite::Lingual];
const PREMOLAR_FURCATION_SITES: [PerioSite; 2] = [PerioSite::MesioBuccal, PerioSite::DistoBuccal];

pub const FURCATION_SITES: [(u8, &[PerioSite]); 14] = [
    (1, &UPPER_MOLAR_FURCATION_SITES),
    (2, &UPPER_MOLAR_FURCATION_SITES),
    (3, &UPPER_MOLAR_FURCATION_SITES),
    (14, &UPPER_MOLAR_FURCATION_SITES),
    (15, &UPPER_MOLAR_FURCATION_SITES),
    (16, &UPPER_MOLAR_FURCATION_SITES),
    (17, &LOWER_MOLAR_FURCATION_SITES),
    (18, &LOWER_MOLAR_FURCATION_SITES),
    (19, &LOWER_MOLAR_FURCATION_SITES),
    (30, &LOWER_MOLAR_FURCATION_SITES),
    (31, &LOWER_MOLAR_FURCATION_SITES),
    (32, &LOWER_MOLAR_FURCATION_SITES),
    (5, &PREMOLAR_FURCATION_SITES),
    (12, &PREMOLAR_FURCATION_SITES),
];

const RECORD_PERIO_EXAM: &str = "record_perio_exam";
const RECORD_PERIO_READINGS: &str = "record_perio_readings";
const LIST_PERIO_EXAMS: &str = "list_perio_exams";
const PRINT_PERIO_REPORT: &str = "print_perio_report";
const ADD_PERIO_READINGS: &str = "add_perio_readings";
const REVISE_PERIO_EXAM: &str = "revise_perio_exam";
const STAGE_PERIO_EXAM: &str = "stage_perio_exam";
const FINISH_PERIO_EXAM: &str = "finish_perio_exam";
const RECORD_BONE_LOSS: &str = "record_bone_loss";
const CARRY_FORWARD_PERIO_EXAM: &str = "carry_forward_perio_exam";
const RECORD_PERIO_SURFACE_RECESSION: &str = "record_perio_surface_recession";
const CURRENT_PERIO_EXAM: &str = "current_perio_exam";
const REPLAY_PERIO_EXAM: &str = "replay_perio_exam";
const EXPORT_PERIO_EXAM: &str = "export_perio_exam";
const PERIO_EXAM_VERSIONS: &str = "perio_exam_versions";
const DECIDE_SRP_RECOMMENDATION: &str = "decide_srp_recommendation";
pub(crate) const PERIO_EXAM_TABLE: &str = "perio_exam";
const PERIO_SRP_DECISION_TABLE: &str = "perio_srp_decision";
const SRP_PLAN_LABEL: &str = "SRP recommendation";

pub use prakari_rules::perio_lifecycle::{exam_lifecycle, readings_lifecycle};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const CORRECT_CHART: Access = Access {
    permission: Permission::ChartCorrectOwn,
    office_id: None,
};
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const WRITE_PLANS: Access = Access {
    permission: Permission::PlanWrite,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
pub enum PerioSite {
    #[serde(rename = "DB")]
    DistoBuccal,
    #[serde(rename = "B")]
    Buccal,
    #[serde(rename = "MB")]
    MesioBuccal,
    #[serde(rename = "DL")]
    DistoLingual,
    #[serde(rename = "L")]
    Lingual,
    #[serde(rename = "ML")]
    MesioLingual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerioGrade {
    A,
    B,
    C,
}

impl PerioGrade {
    pub const ALL: [PerioGrade; 3] = [PerioGrade::A, PerioGrade::B, PerioGrade::C];

    pub fn as_str(self) -> &'static str {
        match self {
            PerioGrade::A => "A",
            PerioGrade::B => "B",
            PerioGrade::C => "C",
        }
    }

    pub fn parse(text: &str) -> Option<PerioGrade> {
        PerioGrade::ALL
            .into_iter()
            .find(|grade| grade.as_str() == text)
    }
}

impl FromSql for PerioGrade {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        PerioGrade::parse(text).ok_or_else(|| {
            FromSqlError::Other(format!("perio grade outside the closed list: {text}").into())
        })
    }
}

pub fn furcation_sites(tooth: u8) -> &'static [PerioSite] {
    FURCATION_SITES
        .iter()
        .find(|(candidate, _)| *candidate == tooth)
        .map_or(&[], |(_, sites)| sites)
}

impl PerioSite {
    pub const ALL: [PerioSite; 6] = [
        PerioSite::DistoBuccal,
        PerioSite::Buccal,
        PerioSite::MesioBuccal,
        PerioSite::DistoLingual,
        PerioSite::Lingual,
        PerioSite::MesioLingual,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PerioSite::DistoBuccal => "DB",
            PerioSite::Buccal => "B",
            PerioSite::MesioBuccal => "MB",
            PerioSite::DistoLingual => "DL",
            PerioSite::Lingual => "L",
            PerioSite::MesioLingual => "ML",
        }
    }

    pub fn parse(text: &str) -> Option<PerioSite> {
        PerioSite::ALL
            .into_iter()
            .find(|site| site.as_str() == text)
    }
}

impl FromSql for PerioSite {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        PerioSite::parse(text).ok_or_else(|| {
            FromSqlError::Other(format!("perio site outside the closed list: {text}").into())
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ToothRange {
    pub first: u8,
    pub last: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioSurface {
    Facial,
    Lingual,
}

impl PerioSurface {
    pub const fn as_str(self) -> &'static str {
        match self {
            PerioSurface::Facial => "facial",
            PerioSurface::Lingual => "lingual",
        }
    }

    pub fn parse(text: &str) -> Option<PerioSurface> {
        match text {
            "facial" => Some(PerioSurface::Facial),
            "lingual" => Some(PerioSurface::Lingual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceRecessionInput<'a> {
    pub chart_id: &'a str,
    pub exam_id: Option<&'a str>,
    pub exam_on: Option<NaiveDate>,
    pub tooth: u8,
    pub surface: PerioSurface,
    pub max_recession_mm: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerioEntry<'a> {
    pub teeth: ToothRange,
    pub sites: &'a [PerioSite],
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: Option<bool>,
    pub suppuration: Option<bool>,
    pub recession_mm: Option<i64>,
    pub fill_empty_only: bool,
    pub mobility: Option<u8>,
    pub furcation: Option<u8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: Option<bool>,
    pub plaque: Option<bool>,
    pub calculus: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPerioExam<'a> {
    pub chart_id: &'a str,
    pub exam_on: NaiveDate,
    pub entries: &'a [PerioEntry<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarriedPerioExam<'a> {
    pub chart_id: &'a str,
    pub exam_on: NaiveDate,
    pub from_exam_id: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisedPerioExam<'a> {
    pub exam_id: &'a str,
    pub entries: &'a [PerioEntry<'a>],
    pub reason: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenSite {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: Option<bool>,
    pub suppuration: Option<bool>,
    pub recession_mm: Option<i8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: Option<bool>,
    pub plaque: Option<bool>,
    pub calculus: Option<bool>,
}

pub fn sites_written_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<WrittenSite>> {
    chart_events::perio::sites_written_by(db, command_id)
}

pub fn exam_revision(db: &Db, exam_id: &str) -> rusqlite::Result<i64> {
    chart_events::perio::exam_revision(db, exam_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioSiteReading {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: bool,
    pub suppuration: bool,
    pub recession_mm: Option<i8>,
    pub furcation: Option<u8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
    pub author_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioToothReading {
    pub tooth: u8,
    pub mobility: Option<u8>,
    pub facial_max_recession_mm: Option<i8>,
    pub lingual_max_recession_mm: Option<i8>,
    pub author_event_id: String,
}

impl PerioSiteReading {
    fn depth_plus_recession(&self) -> Option<i16> {
        Some(i16::from(self.depth_mm?) + i16::from(self.recession_mm?))
    }

    pub fn cal_mm(&self) -> Option<i16> {
        self.depth_plus_recession().filter(|sum| *sum >= 0)
    }

    pub fn cal_inconsistent(&self) -> bool {
        self.depth_plus_recession().is_some_and(|sum| sum < 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarriedSite {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: bool,
    pub recession_mm: Option<i8>,
}

impl CarriedSite {
    fn has_depth_part(&self) -> bool {
        self.depth_mm.is_some() || self.under_threshold
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedFrom {
    pub exam_id: String,
    pub exam_on: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ValueOriginPayload")]
pub enum ValueOrigin {
    Measured,
    Carried,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayedSite {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: bool,
    pub suppuration: bool,
    pub recession_mm: Option<i8>,
    pub cal_mm: Option<i16>,
    pub cal_inconsistent: bool,
    pub furcation: Option<u8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
    pub depth_provenance: ValueOrigin,
    pub recession_provenance: ValueOrigin,
    pub bleeding_provenance: ValueOrigin,
    pub author_event_id: Option<String>,
}

impl DisplayedSite {
    fn of(
        tooth: u8,
        site: PerioSite,
        measured: Option<&PerioSiteReading>,
        carried: Option<&CarriedSite>,
    ) -> DisplayedSite {
        let measured_depth =
            measured.filter(|reading| reading.depth_mm.is_some() || reading.under_threshold);
        let carried_depth = carried.filter(|carried| carried.has_depth_part());
        let (depth_mm, under_threshold, depth_provenance) = match (measured_depth, carried_depth) {
            (Some(reading), _) => (
                reading.depth_mm,
                reading.under_threshold,
                ValueOrigin::Measured,
            ),
            (None, Some(carried)) => (
                carried.depth_mm,
                carried.under_threshold,
                ValueOrigin::Carried,
            ),
            (None, None) => (None, false, ValueOrigin::Measured),
        };
        let (recession_mm, recession_provenance) = match (
            measured.and_then(|reading| reading.recession_mm),
            carried.and_then(|carried| carried.recession_mm),
        ) {
            (Some(recession), _) => (Some(recession), ValueOrigin::Measured),
            (None, Some(recession)) => (Some(recession), ValueOrigin::Carried),
            (None, None) => (None, ValueOrigin::Measured),
        };
        let (bleeding, bleeding_provenance) = match (measured, carried) {
            (Some(reading), _) => (reading.bleeding, ValueOrigin::Measured),
            (None, Some(carried)) => (carried.bleeding, ValueOrigin::Carried),
            (None, None) => (false, ValueOrigin::Measured),
        };
        DisplayedSite {
            tooth,
            site,
            depth_mm,
            under_threshold,
            bleeding,
            suppuration: measured.is_some_and(|reading| reading.suppuration),
            recession_mm,
            cal_mm: measured.and_then(PerioSiteReading::cal_mm),
            cal_inconsistent: measured.is_some_and(PerioSiteReading::cal_inconsistent),
            furcation: measured.and_then(|reading| reading.furcation),
            mgj_mm: measured.and_then(|reading| reading.mgj_mm),
            mucogingival_defect: measured.is_some_and(|reading| reading.mucogingival_defect),
            plaque: measured.is_some_and(|reading| reading.plaque),
            calculus: measured.is_some_and(|reading| reading.calculus),
            depth_provenance,
            recession_provenance,
            bleeding_provenance,
            author_event_id: measured.map(|reading| reading.author_event_id.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExamProjection {
    pub id: String,
    pub chart_id: String,
    pub exam_on: String,
    pub recorded_at: String,
    pub status: String,
    pub finished_at: Option<String>,
    pub last_event_id: String,
    pub revision: i64,
    pub stage: Option<u8>,
    pub grade: Option<PerioGrade>,
    pub carried_from_exam_id: Option<String>,
    pub bone_loss_pct: Option<u8>,
    pub sites: Vec<PerioSiteReading>,
    pub teeth: Vec<PerioToothReading>,
    pub carried: Vec<CarriedSite>,
    pub absent_teeth: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExamSnapshot {
    pub status: String,
    pub recorded_at: String,
    pub finished_at: Option<String>,
    pub stage: Option<u8>,
    pub grade: Option<PerioGrade>,
    pub bone_loss_pct: Option<u8>,
    pub sites: Vec<PerioSiteReading>,
    pub teeth: Vec<PerioToothReading>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioRevisionChange {
    pub tooth: u8,
    pub site: Option<PerioSite>,
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioRevisionRecord {
    pub event_id: String,
    pub recorded_at: String,
    pub actor_user_id: String,
    pub actor_name: String,
    pub reason: String,
    pub changes: Vec<PerioRevisionChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExamVersions {
    pub exam_id: String,
    pub chart_id: String,
    pub exam_on: String,
    pub revision: i64,
    pub original_finalized: Option<PerioExamSnapshot>,
    pub current: PerioExamSnapshot,
    pub revisions: Vec<PerioRevisionRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PerioRevisionCheck {
    pub expected_revision: Option<i64>,
    pub resolve_conflict: bool,
}

impl PerioExamProjection {
    pub fn displayed_sites(&self) -> Vec<DisplayedSite> {
        let measured: BTreeMap<(u8, PerioSite), &PerioSiteReading> = self
            .sites
            .iter()
            .map(|reading| ((reading.tooth, reading.site), reading))
            .collect();
        let carried: BTreeMap<(u8, PerioSite), &CarriedSite> = self
            .carried
            .iter()
            .map(|carried| ((carried.tooth, carried.site), carried))
            .collect();
        let places: BTreeSet<(u8, PerioSite)> =
            measured.keys().chain(carried.keys()).copied().collect();
        places
            .into_iter()
            .map(|(tooth, site)| {
                DisplayedSite::of(
                    tooth,
                    site,
                    measured.get(&(tooth, site)).copied(),
                    carried.get(&(tooth, site)).copied(),
                )
            })
            .collect()
    }
}

pub const ASSESSED_SITE: &str = "(depth_mm IS NOT NULL OR under_threshold = 1 OR bleeding = 1)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PerioCoveragePayload")]
pub enum PerioCoverage {
    Complete,
    Partial,
}

impl PerioCoverage {
    pub fn of(sites_assessed: u32, sites_eligible: u32) -> PerioCoverage {
        if sites_assessed >= sites_eligible {
            PerioCoverage::Complete
        } else {
            PerioCoverage::Partial
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExamSummary {
    pub id: String,
    pub exam_on: String,
    pub status: String,
    pub site_count: u32,
    pub sites_eligible: u32,
    pub sites_assessed: u32,
    pub coverage: PerioCoverage,
    pub takes_readings: bool,
    pub carry_source: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoReadingsReason {
    Pontic,
    Unerupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilledBand {
    pub teeth: Vec<u8>,
    pub sites: Vec<PerioSite>,
}

#[derive(Debug)]
pub enum PerioError {
    Clinical(ClinicalError),
    NoEntries,
    NoSites,
    NothingToSet,
    InvalidToothRange,
    DepthOutOfRange,
    UnderWithDepth,
    RecessionOutOfRange,
    MobilityOutOfRange,
    FurcationOutOfRange,
    FurcationSiteInvalid {
        tooth: u8,
    },
    MgjOutOfRange,
    InvalidTooth,
    FillEmptyOnlyPart,
    StageOutOfRange,
    BoneLossOutOfRange,
    ToothMissing {
        teeth: Vec<u8>,
    },
    ToothTakesNoReadings {
        tooth: u8,
        reason: NoReadingsReason,
    },
    BandFilled {
        bands: Vec<FilledBand>,
    },
    ExamIncomplete {
        unassessed: u32,
        eligible: u32,
    },
    ExamOnDate {
        is_today: bool,
    },
    SourceInvalid,
    ExamNotFinished,
    QuadrantNotRecommended,
    SrpDecisionAlreadyRecorded,
    OverrideReasonRequired,
    SrpCodeNotConfigured,
    FinalizedDeleteForbidden,
    SiteConflict {
        tooth: u8,
        site: PerioSite,
        committed_depth_mm: Option<u8>,
        attempted_depth_mm: Option<u8>,
        current_revision: i64,
    },
    Database(rusqlite::Error),
}

crate::commands::command_error_impl!(PerioError => Perio);

impl From<ClinicalError> for PerioError {
    fn from(failure: ClinicalError) -> Self {
        PerioError::Clinical(failure)
    }
}

struct ReadingsChange<'a> {
    operation: &'a str,
    event: ExamEvent,
    exam_id: &'a str,
    entries: &'a [PerioEntry<'a>],
    reason: Option<&'a str>,
}

pub fn record_perio_exam(
    db: &Db,
    request: &CommandRequest,
    exam: &NewPerioExam,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, exam.chart_id)?;
    commands::run_refusable(
        db,
        RECORD_PERIO_EXAM,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| record(db, request, RECORD_PERIO_EXAM, exam, command_id),
    )
}

pub fn record_perio_readings(
    db: &Db,
    request: &CommandRequest,
    exam: &NewPerioExam,
) -> Result<String, CommandError> {
    record_perio_readings_checked(db, request, exam, PerioRevisionCheck::default())
}

fn record_perio_readings_checked(
    db: &Db,
    request: &CommandRequest,
    exam: &NewPerioExam,
    check: PerioRevisionCheck,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, exam.chart_id)?;
    commands::run_refusable(
        db,
        RECORD_PERIO_READINGS,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            match live_exam_on(db, exam.chart_id, exam.exam_on)? {
                None => record(db, request, RECORD_PERIO_READINGS, exam, command_id)
                    .map_err(CommandError::from),
                Some(exam_id) => {
                    prepare_readings(db, &exam_id, exam.entries, ExamEvent::AddReadings)?;
                    let placements = fill_empty_sites(db, &exam_id, exam.entries)?;
                    let entries = placed_entries(&placements);
                    check_site_conflict(db, &exam_id, &entries, check)?;
                    require_added_replacements(
                        db,
                        request.user_id,
                        &exam_id,
                        &replacing_entries(&placements),
                    )?;
                    let change = ReadingsChange {
                        operation: RECORD_PERIO_READINGS,
                        event: ExamEvent::AddReadings,
                        exam_id: &exam_id,
                        entries: &entries,
                        reason: None,
                    };
                    write_readings(db, request, &change, command_id).map_err(CommandError::from)
                }
            }
        },
    )
}

pub fn add_perio_readings(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<String, CommandError> {
    add_perio_readings_checked(db, request, exam_id, entries, PerioRevisionCheck::default())
}

fn add_perio_readings_checked(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    entries: &[PerioEntry],
    check: PerioRevisionCheck,
) -> Result<String, CommandError> {
    let patient_id = patient_of_exam(db, exam_id)?;
    commands::run_refusable(
        db,
        ADD_PERIO_READINGS,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            prepare_readings(db, exam_id, entries, ExamEvent::AddReadings)?;
            let placements = fill_empty_sites(db, exam_id, entries)?;
            let entries = placed_entries(&placements);
            check_site_conflict(db, exam_id, &entries, check)?;
            require_added_replacements(
                db,
                request.user_id,
                exam_id,
                &replacing_entries(&placements),
            )?;
            let change = ReadingsChange {
                operation: ADD_PERIO_READINGS,
                event: ExamEvent::AddReadings,
                exam_id,
                entries: &entries,
                reason: None,
            };
            write_readings(db, request, &change, command_id).map_err(CommandError::from)
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioRecording {
    pub exam_id: String,
    pub written: Vec<WrittenSite>,
}

pub fn record_perio_readings_reporting(
    db: &Db,
    request: &CommandRequest,
    exam: &NewPerioExam,
    check: PerioRevisionCheck,
) -> Result<PerioRecording, CommandError> {
    let exam_id = record_perio_readings_checked(db, request, exam, check)?;
    recording_of(db, RECORD_PERIO_READINGS, request, exam_id)
}

pub fn add_perio_readings_reporting(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    entries: &[PerioEntry],
    check: PerioRevisionCheck,
) -> Result<PerioRecording, CommandError> {
    let exam_id = add_perio_readings_checked(db, request, exam_id, entries, check)?;
    recording_of(db, ADD_PERIO_READINGS, request, exam_id)
}

fn attempted_depth_for(entries: &[PerioEntry], tooth: u8, site: PerioSite) -> Option<u8> {
    let mut depth = None;
    for entry in entries {
        if (entry.teeth.first..=entry.teeth.last).contains(&tooth) && entry.sites.contains(&site) {
            if entry.depth_mm.is_some() {
                depth = entry.depth_mm;
            } else if entry.under_threshold {
                depth = None;
            }
        }
    }
    depth
}

fn check_site_conflict(
    db: &Db,
    exam_id: &str,
    entries: &[PerioEntry],
    check: PerioRevisionCheck,
) -> Result<(), PerioError> {
    let Some(expected) = check.expected_revision else {
        return Ok(());
    };
    let current_revision = chart_events::perio::exam_revision(db, exam_id)?;
    if current_revision <= expected {
        return Ok(());
    }
    let (touched_sites, touched_teeth) =
        chart_events::perio::touched_after_revision(db, exam_id, expected)?;
    let incoming_sites = places_of(entries);
    if let Some((tooth, site)) = incoming_sites
        .into_iter()
        .find(|place| touched_sites.contains(place))
    {
        let committed_depth_mm = stored_sites(db, exam_id)?
            .into_iter()
            .find(|reading| reading.tooth == tooth && reading.site == site)
            .and_then(|reading| reading.depth_mm);
        let attempted_depth_mm = attempted_depth_for(entries, tooth, site);
        return Err(PerioError::SiteConflict {
            tooth,
            site,
            committed_depth_mm,
            attempted_depth_mm,
            current_revision,
        });
    }
    if let Some(tooth) = mobility_teeth_of(entries)
        .into_iter()
        .find(|tooth| touched_teeth.contains(tooth))
    {
        return Err(PerioError::SiteConflict {
            tooth,
            site: PerioSite::MesioBuccal,
            committed_depth_mm: None,
            attempted_depth_mm: None,
            current_revision,
        });
    }
    Ok(())
}

fn recording_of(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    exam_id: String,
) -> Result<PerioRecording, CommandError> {
    let written = match commands::stored_command_id(db, operation, request)? {
        Some(command_id) => sites_written_by(db, &command_id)?,
        None => Vec::new(),
    };
    Ok(PerioRecording { exam_id, written })
}

pub fn revise_perio_exam(
    db: &Db,
    request: &CommandRequest,
    revision: &RevisedPerioExam,
) -> Result<String, CommandError> {
    let patient_id = patient_of_exam(db, revision.exam_id)?;
    let places = places_of(revision.entries);
    let teeth = mobility_teeth_of(revision.entries);
    commands::run_on_original(
        db,
        REVISE_PERIO_EXAM,
        request,
        &[CORRECT_CHART],
        Original::PerioSites {
            exam_id: revision.exam_id,
            places: &places,
            teeth: &teeth,
        },
        patient_id.as_deref(),
        |db, command_id| {
            require_reason(revision.reason)?;
            let change = ReadingsChange {
                operation: REVISE_PERIO_EXAM,
                event: ExamEvent::Revise,
                exam_id: revision.exam_id,
                entries: revision.entries,
                reason: Some(revision.reason),
            };
            write_readings(db, request, &change, command_id)
        },
    )
}

pub fn stage_perio_exam(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    stage: u8,
    grade: PerioGrade,
) -> Result<String, CommandError> {
    let patient_id = patient_of_exam(db, exam_id)?;
    commands::run_refusable(
        db,
        STAGE_PERIO_EXAM,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            if !(FIRST_STAGE..=LAST_STAGE).contains(&stage) {
                return Err(PerioError::StageOutOfRange.into());
            }
            let (chart_id, _, status) = exam_row(db, exam_id)?
                .ok_or(PerioError::Clinical(ClinicalError::UnknownPerioExam))?;
            open_exam(
                stored_exam_state(&status)?,
                ExamEvent::Stage,
                exam_context(db, exam_id)?,
            )?;
            let owner = writable_chart(db, &chart_id).map_err(PerioError::from)?;
            #[derive(Serialize)]
            struct StagePayload<'a> {
                stage: u8,
                grade: &'a str,
            }
            let payload = crate::db::to_json(&StagePayload {
                stage,
                grade: grade.as_str(),
            })
            .map_err(PerioError::from)?;
            clinical::append(
                db,
                command_id,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::PerioExam,
                    stream_id: exam_id,
                    event_type: ExamEvent::Stage.as_str(),
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )
            .map_err(PerioError::from)?;
            commands::audit_success(
                db,
                request,
                STAGE_PERIO_EXAM,
                PERIO_EXAM_TABLE,
                exam_id,
                Some(&owner.patient_id),
                command_id,
            )?;
            Ok(exam_id.to_string())
        },
    )
}

pub fn record_bone_loss(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    bone_loss_pct: i64,
) -> Result<String, CommandError> {
    let patient_id = patient_of_exam(db, exam_id)?;
    commands::run_refusable(
        db,
        RECORD_BONE_LOSS,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            if !(MIN_BONE_LOSS_PCT..=MAX_BONE_LOSS_PCT).contains(&bone_loss_pct) {
                return Err(PerioError::BoneLossOutOfRange.into());
            }
            let (chart_id, _, status) = exam_row(db, exam_id)?
                .ok_or(PerioError::Clinical(ClinicalError::UnknownPerioExam))?;
            open_exam(
                stored_exam_state(&status)?,
                ExamEvent::RecordBoneLoss,
                exam_context(db, exam_id)?,
            )?;
            let owner = writable_chart(db, &chart_id).map_err(PerioError::from)?;
            #[derive(Serialize)]
            struct BoneLossPayload {
                bone_loss_pct: i64,
            }
            let payload =
                crate::db::to_json(&BoneLossPayload { bone_loss_pct }).map_err(PerioError::from)?;
            clinical::append(
                db,
                command_id,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::PerioExam,
                    stream_id: exam_id,
                    event_type: ExamEvent::RecordBoneLoss.as_str(),
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )
            .map_err(PerioError::from)?;
            commands::audit_success(
                db,
                request,
                RECORD_BONE_LOSS,
                PERIO_EXAM_TABLE,
                exam_id,
                Some(&owner.patient_id),
                command_id,
            )?;
            Ok(exam_id.to_string())
        },
    )
}

pub fn finish_perio_exam(
    db: &Db,
    request: &CommandRequest,
    exam_id: &str,
    acknowledge_incomplete: bool,
) -> Result<String, CommandError> {
    let patient_id = patient_of_exam(db, exam_id)?;
    commands::run_refusable(
        db,
        FINISH_PERIO_EXAM,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            let (chart_id, exam_on, status) = exam_row(db, exam_id)?
                .ok_or(PerioError::Clinical(ClinicalError::UnknownPerioExam))?;
            open_exam(
                stored_exam_state(&status)?,
                ExamEvent::Finish,
                exam_context(db, exam_id)?,
            )?;
            let owner = writable_chart(db, &chart_id).map_err(PerioError::from)?;
            let sites_assessed = sites_assessed(db, exam_id).map_err(PerioError::from)?;
            let sites_eligible =
                sites_eligible(db, &chart_id, exam_on).map_err(PerioError::from)?;
            let incomplete = sites_assessed < sites_eligible;
            if incomplete && !acknowledge_incomplete {
                return Err(PerioError::ExamIncomplete {
                    unassessed: sites_eligible - sites_assessed,
                    eligible: sites_eligible,
                }
                .into());
            }
            let acknowledged = incomplete && acknowledge_incomplete;
            #[derive(Serialize)]
            struct FinishPayload {
                sites_assessed: u32,
                sites_eligible: u32,
                acknowledged_incomplete: bool,
            }
            let payload = crate::db::to_json(&FinishPayload {
                sites_assessed,
                sites_eligible,
                acknowledged_incomplete: acknowledged,
            })
            .map_err(PerioError::from)?;
            clinical::append(
                db,
                command_id,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::PerioExam,
                    stream_id: exam_id,
                    event_type: ExamEvent::Finish.as_str(),
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )
            .map_err(PerioError::from)?;
            commands::audit_success(
                db,
                request,
                FINISH_PERIO_EXAM,
                PERIO_EXAM_TABLE,
                exam_id,
                Some(&owner.patient_id),
                command_id,
            )?;
            Ok(exam_id.to_string())
        },
    )
}

pub fn carry_forward_perio_exam(
    db: &Db,
    request: &CommandRequest,
    exam: &CarriedPerioExam,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, exam.chart_id)?;
    commands::run_refusable(
        db,
        CARRY_FORWARD_PERIO_EXAM,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| carry_forward(db, request, exam, command_id).map_err(CommandError::from),
    )
}

fn carry_forward(
    db: &Db,
    request: &CommandRequest,
    exam: &CarriedPerioExam,
    command_id: &Command,
) -> Result<String, PerioError> {
    let owner = writable_chart(db, exam.chart_id)?;
    if finished_exam_on(db, exam.chart_id, exam.exam_on)? {
        return Err(PerioError::Clinical(ClinicalError::PerioExamFinished));
    }
    if live_exam_on(db, exam.chart_id, exam.exam_on)?.is_some() {
        let today = local_time::the_practice_today(db).map_err(ClinicalError::from)?;
        return Err(PerioError::ExamOnDate {
            is_today: exam.exam_on == today,
        });
    }
    require_earlier_source(db, exam)?;
    open_exam(
        ExamState::Absent,
        ExamEvent::CarryForward,
        ExamContext {
            readings_still_stand: false,
            revision_stands: false,
        },
    )?;
    let eligible = eligible_teeth(db, exam.chart_id, exam.exam_on)?;
    let sites: Vec<CarriedSite> = stored_sites(db, exam.from_exam_id)?
        .iter()
        .filter(|reading| eligible.contains(&reading.tooth))
        .filter_map(carried_from)
        .collect();
    let exam_id = new_ulid(db)?;
    let payload = carried_payload(db, exam, &sites)?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: exam.chart_id,
            stream_type: StreamType::PerioExam,
            stream_id: &exam_id,
            event_type: ExamEvent::CarryForward.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        CARRY_FORWARD_PERIO_EXAM,
        PERIO_EXAM_TABLE,
        &exam_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(exam_id)
}

fn require_earlier_source(db: &Db, exam: &CarriedPerioExam) -> Result<(), PerioError> {
    match exam_row(db, exam.from_exam_id)? {
        Some((chart_id, exam_on, status))
            if chart_id == exam.chart_id
                && exam_on < exam.exam_on
                && status != ExamState::ENTERED_IN_ERROR
                && has_carryable_sites(db, exam.from_exam_id)? =>
        {
            Ok(())
        }
        _ => Err(PerioError::SourceInvalid),
    }
}

pub(crate) fn require_carry_undoable(
    db: &Db,
    created: &[CreatedStream],
) -> Result<(), ClinicalError> {
    for stream in created
        .iter()
        .filter(|stream| stream.stream_type == StreamType::PerioExam.as_str())
    {
        let event_types = chart_events::perio::event_types(db, &stream.stream_id)?;
        let carried = event_types.first().map(String::as_str) == Some(ExamEvent::CARRIED_FORWARD);
        let (_, _, status) =
            exam_row(db, &stream.stream_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
        if !carried || status == ExamState::ENTERED_IN_ERROR {
            continue;
        }
        let context = exam_context(db, &stream.stream_id)?;
        let has = |event: &str| event_types.iter().any(|stored| stored == event);
        let cause = if context.readings_still_stand {
            Some(CarryUndoCause::ReadingsStand)
        } else if has(ExamEvent::FINISHED) {
            Some(CarryUndoCause::Finished)
        } else if has(ExamEvent::STAGED) {
            Some(CarryUndoCause::Staged)
        } else if context.revision_stands {
            Some(CarryUndoCause::Revised)
        } else {
            None
        };
        if let Some(cause) = cause {
            return Err(ClinicalError::CarryNotUndoable(cause));
        }
    }
    Ok(())
}

fn has_carryable_sites(db: &Db, exam_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM perio_site WHERE perio_exam_id = ?1 AND \
         (depth_mm IS NOT NULL OR under_threshold = 1 OR bleeding = 1 OR recession_mm IS NOT NULL))",
        [exam_id],
        |row| row.get(0),
    )
}

fn has_depth_sites(db: &Db, exam_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM perio_site WHERE perio_exam_id = ?1 AND \
         depth_mm IS NOT NULL)",
        [exam_id],
        |row| row.get(0),
    )
}

fn carried_from(reading: &PerioSiteReading) -> Option<CarriedSite> {
    let carried = CarriedSite {
        tooth: reading.tooth,
        site: reading.site,
        depth_mm: reading.depth_mm,
        under_threshold: reading.under_threshold,
        bleeding: reading.bleeding,
        recession_mm: reading.recession_mm,
    };
    (carried.has_depth_part() || carried.bleeding || carried.recession_mm.is_some())
        .then_some(carried)
}

fn carried_payload(
    _db: &Db,
    exam: &CarriedPerioExam,
    sites: &[CarriedSite],
) -> Result<String, PerioError> {
    #[derive(Serialize)]
    struct CarriedSitePayload<'a> {
        tooth: u8,
        site: &'a str,
        depth_mm: Option<u8>,
        under_threshold: bool,
        bleeding: bool,
        recession_mm: Option<i8>,
    }
    #[derive(Serialize)]
    struct CarriedPayload<'a> {
        exam_on: String,
        from_exam_id: &'a str,
        sites: Vec<CarriedSitePayload<'a>>,
    }
    let sites = sites
        .iter()
        .map(|carried| CarriedSitePayload {
            tooth: carried.tooth,
            site: carried.site.as_str(),
            depth_mm: carried.depth_mm,
            under_threshold: carried.under_threshold,
            bleeding: carried.bleeding,
            recession_mm: carried.recession_mm,
        })
        .collect();
    Ok(crate::db::to_json(&CarriedPayload {
        exam_on: date_text(exam.exam_on),
        from_exam_id: exam.from_exam_id,
        sites,
    })?)
}

#[derive(Debug)]
pub struct PerioExamRead {
    pub exam: PerioExamProjection,
    pub corrections: ExamCorrections,
}

fn with_corrections(
    db: &Db,
    reader: &Reader,
    exam: Option<PerioExamProjection>,
) -> Result<Option<PerioExamRead>, ClinicalError> {
    exam.map(|exam| {
        let total_teeth = u32::from(LAST_TOOTH - FIRST_TOOTH + 1);
        let sites_eligible = total_teeth.saturating_sub(exam.absent_teeth.len() as u32)
            * PerioSite::ALL.len() as u32;
        let corrections = exam_corrections(db, reader, &exam, sites_eligible)?;
        Ok(PerioExamRead { exam, corrections })
    })
    .transpose()
}

pub fn current_perio_exam(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Option<PerioExamRead>, CommandError> {
    commands::read(
        db,
        reader,
        CURRENT_PERIO_EXAM,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| {
            let exam = with_absent_teeth(db, latest_exam(db, chart_id)?)?;
            with_corrections(db, reader, exam)
        },
    )
}

pub fn list_perio_exams(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    on: NaiveDate,
) -> Result<Vec<PerioExamSummary>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_PERIO_EXAMS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| exam_summaries(db, chart_id, on),
    )
}

pub fn print_perio_report(db: &Db, reader: &Reader, chart_id: &str) -> Result<(), CommandError> {
    commands::read(
        db,
        reader,
        PRINT_PERIO_REPORT,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| {
            patient_of_chart(db, chart_id)?
                .ok_or(ClinicalError::UnknownChart)
                .map(drop)
        },
    )
}

pub fn replay_perio_exam(
    db: &Db,
    reader: &Reader,
    exam_id: &str,
) -> Result<Option<PerioExamRead>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_PERIO_EXAM,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: PERIO_EXAM_TABLE,
            id: exam_id,
        },
        |db| {
            let exam = with_absent_teeth(db, chart_events::perio::replay(db, exam_id)?)?;
            with_corrections(db, reader, exam)
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PerioExportDepthStatePayload")]
pub enum PerioExportDepthState {
    Measured,
    Unavailable,
    UnderThreshold,
    Carried,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PerioExportRecessionStatePayload")]
pub enum PerioExportRecessionState {
    Measured,
    Unavailable,
    Carried,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PerioExportCalStatePayload")]
pub enum PerioExportCalState {
    Measured,
    Unavailable,
    Inconsistent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExportSite {
    pub tooth: u8,
    pub site: PerioSite,
    pub depth_mm: Option<u8>,
    pub depth_state: PerioExportDepthState,
    pub recession_mm: Option<i8>,
    pub recession_state: PerioExportRecessionState,
    pub cal_mm: Option<i16>,
    pub cal_state: PerioExportCalState,
    pub bleeding: bool,
    pub suppuration: bool,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExportSurfaceObservation {
    pub tooth: u8,
    pub facial_max_recession_mm: Option<i8>,
    pub lingual_max_recession_mm: Option<i8>,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioExamExport {
    pub exam_id: String,
    pub exam_on: String,
    pub patient_id: String,
    pub margin_convention: String,
    pub cal_formula: String,
    pub sites: Vec<PerioExportSite>,
    pub surface_observations: Vec<PerioExportSurfaceObservation>,
}

pub fn export_perio_exam(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    exam_id: &str,
) -> Result<Option<PerioExamExport>, CommandError> {
    commands::read(
        db,
        reader,
        EXPORT_PERIO_EXAM,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: PERIO_EXAM_TABLE,
            id: exam_id,
        },
        |db| build_exam_export(db, chart_id, exam_id),
    )
}

fn build_exam_export(
    db: &Db,
    chart_id: &str,
    exam_id: &str,
) -> Result<Option<PerioExamExport>, ClinicalError> {
    let Some(exam) = load_exam(db, exam_id)? else {
        return Ok(None);
    };
    if exam.chart_id != chart_id {
        return Ok(None);
    }
    let Some(patient_id) = patient_of_chart(db, chart_id)? else {
        return Ok(None);
    };
    let exam_on = parse_date(&exam.exam_on).ok_or(ClinicalError::UnknownPerioExam)?;
    let eligible = eligible_teeth(db, chart_id, exam_on)?;
    let displayed: BTreeMap<(u8, PerioSite), DisplayedSite> = exam
        .displayed_sites()
        .into_iter()
        .map(|site| ((site.tooth, site.site), site))
        .collect();
    let mut sites = Vec::with_capacity(eligible.len() * PerioSite::ALL.len());
    for tooth in &eligible {
        for site in PerioSite::ALL {
            sites.push(export_site(*tooth, site, displayed.get(&(*tooth, site))));
        }
    }
    let surface_observations = exam
        .teeth
        .iter()
        .filter(|tooth| {
            tooth.facial_max_recession_mm.is_some() || tooth.lingual_max_recession_mm.is_some()
        })
        .map(|tooth| PerioExportSurfaceObservation {
            tooth: tooth.tooth,
            facial_max_recession_mm: tooth.facial_max_recession_mm,
            lingual_max_recession_mm: tooth.lingual_max_recession_mm,
            scope: SURFACE_OBSERVATION_SCOPE.to_string(),
        })
        .collect();
    Ok(Some(PerioExamExport {
        exam_id: exam.id,
        exam_on: exam.exam_on,
        patient_id,
        margin_convention: EXPORT_MARGIN_CONVENTION.to_string(),
        cal_formula: EXPORT_CAL_FORMULA.to_string(),
        sites,
        surface_observations,
    }))
}

fn export_site(tooth: u8, site: PerioSite, displayed: Option<&DisplayedSite>) -> PerioExportSite {
    let Some(reading) = displayed else {
        return PerioExportSite {
            tooth,
            site,
            depth_mm: None,
            depth_state: PerioExportDepthState::Unavailable,
            recession_mm: None,
            recession_state: PerioExportRecessionState::Unavailable,
            cal_mm: None,
            cal_state: PerioExportCalState::Unavailable,
            bleeding: false,
            suppuration: false,
            mgj_mm: None,
            mucogingival_defect: false,
            plaque: false,
            calculus: false,
        };
    };
    let has_depth = reading.depth_mm.is_some() || reading.under_threshold;
    let (depth_mm, depth_state) = match (has_depth, reading.depth_provenance) {
        (false, _) => (None, PerioExportDepthState::Unavailable),
        (true, ValueOrigin::Carried) => (reading.depth_mm, PerioExportDepthState::Carried),
        (true, ValueOrigin::Measured) if reading.under_threshold => {
            (None, PerioExportDepthState::UnderThreshold)
        }
        (true, ValueOrigin::Measured) => (reading.depth_mm, PerioExportDepthState::Measured),
    };
    let recession_state = match (reading.recession_mm, reading.recession_provenance) {
        (None, _) => PerioExportRecessionState::Unavailable,
        (Some(_), ValueOrigin::Carried) => PerioExportRecessionState::Carried,
        (Some(_), ValueOrigin::Measured) => PerioExportRecessionState::Measured,
    };
    let cal_state = if reading.cal_inconsistent {
        PerioExportCalState::Inconsistent
    } else if reading.cal_mm.is_some() {
        PerioExportCalState::Measured
    } else {
        PerioExportCalState::Unavailable
    };
    PerioExportSite {
        tooth,
        site,
        depth_mm,
        depth_state,
        recession_mm: reading.recession_mm,
        recession_state,
        cal_mm: reading.cal_mm,
        cal_state,
        bleeding: reading.bleeding,
        suppuration: reading.suppuration,
        mgj_mm: reading.mgj_mm,
        mucogingival_defect: reading.mucogingival_defect,
        plaque: reading.plaque,
        calculus: reading.calculus,
    }
}

pub fn perio_exam_versions(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    exam_id: &str,
) -> Result<Option<PerioExamVersions>, CommandError> {
    commands::read(
        db,
        reader,
        PERIO_EXAM_VERSIONS,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: PERIO_EXAM_TABLE,
            id: exam_id,
        },
        |db| -> Result<Option<PerioExamVersions>, ClinicalError> {
            Ok(chart_events::perio::replay_versions(db, exam_id)?
                .filter(|versions| versions.chart_id == chart_id))
        },
    )
}

pub fn record_perio_surface_recession(
    db: &Db,
    request: &CommandRequest,
    input: &SurfaceRecessionInput,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, input.chart_id)?;
    commands::run_refusable_all(
        db,
        RECORD_PERIO_SURFACE_RECESSION,
        request,
        &[RECORD_CHART, VIEW_CHART],
        patient_id.as_deref(),
        |db, command_id| {
            write_surface_recession(db, request, input, command_id).map_err(CommandError::from)
        },
    )
}

fn write_surface_recession(
    db: &Db,
    request: &CommandRequest,
    input: &SurfaceRecessionInput,
    command_id: &Command,
) -> Result<String, PerioError> {
    if !(FIRST_TOOTH..=LAST_TOOTH).contains(&input.tooth) {
        return Err(PerioError::InvalidTooth);
    }
    let max_recession_mm =
        checked_recession(Some(input.max_recession_mm))?.ok_or(PerioError::RecessionOutOfRange)?;
    let owner = writable_chart(db, input.chart_id)?;
    let exam_id = match input.exam_id {
        Some(exam_id) => {
            let (chart_id, exam_on, status) =
                exam_row(db, exam_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
            if chart_id != input.chart_id {
                return Err(PerioError::Clinical(ClinicalError::UnknownPerioExam));
            }
            open_exam(
                stored_exam_state(&status)?,
                ExamEvent::RecordSurfaceRecession,
                exam_context(db, exam_id)?,
            )?;
            require_tooth_eligible(db, input.chart_id, exam_on, input.tooth)?;
            exam_id.to_string()
        }
        None => {
            let exam_on = match input.exam_on {
                Some(day) => day,
                None => local_time::the_practice_today(db).map_err(ClinicalError::from)?,
            };
            if finished_exam_on(db, input.chart_id, exam_on)? {
                return Err(PerioError::Clinical(ClinicalError::PerioExamFinished));
            }
            require_tooth_eligible(db, input.chart_id, exam_on, input.tooth)?;
            match live_exam_on(db, input.chart_id, exam_on)? {
                Some(existing) => existing,
                None => {
                    let created_id = new_ulid(db)?;
                    let recorded = recorded_payload(db, exam_on, &[])?;
                    clinical::append(
                        db,
                        command_id,
                        db.now_utc(),
                        &NewEvent {
                            chart_id: input.chart_id,
                            stream_type: StreamType::PerioExam,
                            stream_id: &created_id,
                            event_type: ExamEvent::Record.as_str(),
                            schema_version: SCHEMA_VERSION,
                            payload: &recorded,
                        },
                    )?;
                    created_id
                }
            }
        }
    };
    #[derive(Serialize)]
    struct SurfaceRecessionPayload<'a> {
        tooth: u8,
        surface: &'a str,
        max_recession_mm: i8,
    }
    let payload = crate::db::to_json(&SurfaceRecessionPayload {
        tooth: input.tooth,
        surface: input.surface.as_str(),
        max_recession_mm,
    })?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: input.chart_id,
            stream_type: StreamType::PerioExam,
            stream_id: &exam_id,
            event_type: ExamEvent::RecordSurfaceRecession.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_PERIO_SURFACE_RECESSION,
        PERIO_EXAM_TABLE,
        &exam_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(exam_id)
}

fn require_tooth_eligible(
    db: &Db,
    chart_id: &str,
    exam_on: NaiveDate,
    tooth: u8,
) -> Result<(), PerioError> {
    let entry = PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites: &[],
        depth_mm: None,
        under_threshold: false,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        mobility: Some(0),
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    };
    require_teeth_present(db, chart_id, exam_on, &[entry])
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExamActionRefusal {
    AlreadyFinished,
    AlreadyInError,
    FinalizedDeleteForbidden,
}

impl ExamActionRefusal {
    pub fn for_enter_in_error(status: &str, allowed_actions: &[ExamEvent]) -> Option<Self> {
        if allowed_actions.contains(&ExamEvent::EnterInError) {
            return None;
        }
        Some(match ExamState::parse(status) {
            Some(ExamState::Finished) => Self::FinalizedDeleteForbidden,
            _ => Self::AlreadyInError,
        })
    }

    pub fn for_finish(status: &str, allowed_actions: &[ExamEvent]) -> Option<Self> {
        if allowed_actions.contains(&ExamEvent::Finish) {
            return None;
        }
        Some(match ExamState::parse(status) {
            Some(ExamState::Finished) => Self::AlreadyFinished,
            _ => Self::AlreadyInError,
        })
    }
}

impl PerioExamProjection {
    pub fn enter_in_error_refusal(
        &self,
        allowed_actions: &[ExamEvent],
    ) -> Option<ExamActionRefusal> {
        ExamActionRefusal::for_enter_in_error(&self.status, allowed_actions)
    }

    pub fn finish_refusal(&self, allowed_actions: &[ExamEvent]) -> Option<ExamActionRefusal> {
        ExamActionRefusal::for_finish(&self.status, allowed_actions)
    }
}

#[derive(Debug)]
pub struct ExamCorrections {
    pub sites_assessed: u32,
    pub sites_eligible: u32,
    pub report: ExamReport,
    pub carried_from: Option<CarriedFrom>,
    pub allowed_actions: Vec<ExamEvent>,
    pub command_of_author_event: BTreeMap<String, String>,
    pub undo_blocks: BTreeMap<String, UndoBlock>,
    pub srp_recommendations: Vec<SrpQuadrantRecommendation>,
}

fn exam_corrections(
    db: &Db,
    reader: &Reader,
    exam: &PerioExamProjection,
    sites_eligible: u32,
) -> Result<ExamCorrections, ClinicalError> {
    let state = ExamState::parse(&exam.status).ok_or(ClinicalError::UnknownPerioExam)?;
    let mut allowed_actions = exam_lifecycle::allowed_actions(state, exam_context(db, &exam.id)?);
    if exam.status == ExamState::FINISHED && waitlist_policy::forbid_delete_finalized_perio(db)? {
        allowed_actions.retain(|action| *action != ExamEvent::EnterInError);
    }
    let authors: BTreeSet<&str> = exam
        .sites
        .iter()
        .map(|site| site.author_event_id.as_str())
        .collect();
    let mut command_of_author_event = BTreeMap::new();
    let mut undo_blocks = BTreeMap::new();
    for author in authors {
        let command_id = chart_events::perio::command_of_event(db, author)?;
        if !command_of_author_event
            .values()
            .any(|known| known == &command_id)
            && let Some(block) = undo_block(db, reader.user_id, &command_id)?
        {
            undo_blocks.entry(command_id.clone()).or_insert(block);
        }
        command_of_author_event
            .entry(author.to_string())
            .or_insert(command_id);
    }
    let sites_assessed = sites_assessed(db, &exam.id)?;
    Ok(ExamCorrections {
        sites_assessed,
        sites_eligible,
        report: exam_report(db, exam, sites_assessed, sites_eligible)?,
        carried_from: carried_from_exam(db, exam)?,
        allowed_actions,
        command_of_author_event,
        undo_blocks,
        srp_recommendations: srp_recommendations_for_exam(db, exam)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExamReport {
    pub bleeding_sites: u32,
    pub bleeding_pct_tenths: Option<u32>,
    pub plaque_sites: u32,
    pub plaque_pct_tenths: Option<u32>,
    pub calculus_sites: u32,
    pub calculus_pct_tenths: Option<u32>,
    pub coverage: PerioCoverage,
    pub sites_carried: u32,
    pub recorded_by: Vec<String>,
}

fn exam_report(
    db: &Db,
    exam: &PerioExamProjection,
    sites_assessed: u32,
    sites_eligible: u32,
) -> rusqlite::Result<ExamReport> {
    let (bleeding_sites, plaque_sites, calculus_sites): (u32, u32, u32) = db
        .conn()
        .prepare_cached(&format!(
            "SELECT COALESCE(SUM(CASE WHEN bleeding = 1 AND {ASSESSED_SITE} THEN 1 ELSE 0 END), 0), \
                    COALESCE(SUM(CASE WHEN plaque = 1 THEN 1 ELSE 0 END), 0), \
                    COALESCE(SUM(CASE WHEN calculus = 1 THEN 1 ELSE 0 END), 0) \
             FROM perio_site WHERE perio_exam_id = ?1"
        ))?
        .query_row([&exam.id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let plaque_denom = sites_assessed.max(plaque_sites);
    let calculus_denom = sites_assessed.max(calculus_sites);
    let sites_carried = exam
        .displayed_sites()
        .iter()
        .filter(|site| !exam.absent_teeth.contains(&site.tooth))
        .filter(|site| {
            [
                site.depth_provenance,
                site.recession_provenance,
                site.bleeding_provenance,
            ]
            .contains(&ValueOrigin::Carried)
        })
        .count() as u32;
    Ok(ExamReport {
        bleeding_sites,
        bleeding_pct_tenths: chart_summary::bleeding_tenths(bleeding_sites, sites_assessed),
        plaque_sites,
        plaque_pct_tenths: chart_summary::bleeding_tenths(plaque_sites, plaque_denom),
        calculus_sites,
        calculus_pct_tenths: chart_summary::bleeding_tenths(calculus_sites, calculus_denom),
        coverage: PerioCoverage::of(sites_assessed, sites_eligible),
        sites_carried,
        recorded_by: chart_events::perio::recorders(db, &exam.id)?,
    })
}

fn carried_from_exam(db: &Db, exam: &PerioExamProjection) -> rusqlite::Result<Option<CarriedFrom>> {
    let Some(source_id) = &exam.carried_from_exam_id else {
        return Ok(None);
    };
    Ok(exam_row(db, source_id)?.map(|(_, exam_on, _)| CarriedFrom {
        exam_id: source_id.clone(),
        exam_on: date_text(exam_on),
    }))
}

fn record(
    db: &Db,
    request: &CommandRequest,
    operation: &str,
    exam: &NewPerioExam,
    command_id: &Command,
) -> Result<String, PerioError> {
    let owner = writable_chart(db, exam.chart_id)?;
    if finished_exam_on(db, exam.chart_id, exam.exam_on)? {
        return Err(PerioError::Clinical(ClinicalError::PerioExamFinished));
    }
    require_valid_entries(exam.entries)?;
    require_teeth_present(db, exam.chart_id, exam.exam_on, exam.entries)?;
    open_exam(
        ExamState::Absent,
        ExamEvent::Record,
        ExamContext {
            readings_still_stand: false,
            revision_stands: false,
        },
    )?;
    let exam_id = new_ulid(db)?;
    let payload = recorded_payload(db, exam.exam_on, exam.entries)?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: exam.chart_id,
            stream_type: StreamType::PerioExam,
            stream_id: &exam_id,
            event_type: ExamEvent::Record.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        PERIO_EXAM_TABLE,
        &exam_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(exam_id)
}

fn depth_part_label(reading: Option<&PerioSiteReading>) -> Option<String> {
    let reading = reading?;
    if reading.under_threshold {
        Some("under".to_string())
    } else {
        reading.depth_mm.map(|depth| depth.to_string())
    }
}

fn flag_label(value: bool) -> String {
    if value { "yes" } else { "no" }.to_string()
}

pub(crate) fn diff_revision_changes(
    before_sites: &[PerioSiteReading],
    after_sites: &[PerioSiteReading],
    before_teeth: &[PerioToothReading],
    after_teeth: &[PerioToothReading],
) -> Vec<PerioRevisionChange> {
    let before_map: BTreeMap<(u8, PerioSite), &PerioSiteReading> = before_sites
        .iter()
        .map(|reading| ((reading.tooth, reading.site), reading))
        .collect();
    let after_map: BTreeMap<(u8, PerioSite), &PerioSiteReading> = after_sites
        .iter()
        .map(|reading| ((reading.tooth, reading.site), reading))
        .collect();
    let places: BTreeSet<(u8, PerioSite)> =
        before_map.keys().chain(after_map.keys()).copied().collect();
    let mut changes = Vec::new();
    for (tooth, site) in places {
        let before = before_map.get(&(tooth, site)).copied();
        let after = after_map.get(&(tooth, site)).copied();
        let before_depth = depth_part_label(before);
        let after_depth = depth_part_label(after);
        if before_depth != after_depth {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "depth_mm".to_string(),
                before: before_depth,
                after: after_depth,
            });
        }
        let before_bleeding = before.map(|reading| flag_label(reading.bleeding));
        let after_bleeding = after.map(|reading| flag_label(reading.bleeding));
        let bleeding_changed = match (before, after) {
            (Some(b), Some(a)) => b.bleeding != a.bleeding,
            (None, Some(a)) => a.bleeding,
            (Some(b), None) => b.bleeding,
            (None, None) => false,
        };
        if bleeding_changed {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "bleeding".to_string(),
                before: before_bleeding,
                after: after_bleeding,
            });
        }
        let before_suppuration = before.map(|reading| flag_label(reading.suppuration));
        let after_suppuration = after.map(|reading| flag_label(reading.suppuration));
        let suppuration_changed = match (before, after) {
            (Some(b), Some(a)) => b.suppuration != a.suppuration,
            (None, Some(a)) => a.suppuration,
            (Some(b), None) => b.suppuration,
            (None, None) => false,
        };
        if suppuration_changed {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "suppuration".to_string(),
                before: before_suppuration,
                after: after_suppuration,
            });
        }
        let before_rec = before
            .and_then(|reading| reading.recession_mm)
            .map(|value| value.to_string());
        let after_rec = after
            .and_then(|reading| reading.recession_mm)
            .map(|value| value.to_string());
        if before_rec != after_rec {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "recession_mm".to_string(),
                before: before_rec,
                after: after_rec,
            });
        }
        let before_furcation = before
            .and_then(|reading| reading.furcation)
            .map(|value| value.to_string());
        let after_furcation = after
            .and_then(|reading| reading.furcation)
            .map(|value| value.to_string());
        if before_furcation != after_furcation {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "furcation".to_string(),
                before: before_furcation,
                after: after_furcation,
            });
        }
        let before_mgj = before
            .and_then(|reading| reading.mgj_mm)
            .map(|value| value.to_string());
        let after_mgj = after
            .and_then(|reading| reading.mgj_mm)
            .map(|value| value.to_string());
        if before_mgj != after_mgj {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "mgj_mm".to_string(),
                before: before_mgj,
                after: after_mgj,
            });
        }
        let before_mgd = before.map(|reading| flag_label(reading.mucogingival_defect));
        let after_mgd = after.map(|reading| flag_label(reading.mucogingival_defect));
        let mgd_changed = match (before, after) {
            (Some(b), Some(a)) => b.mucogingival_defect != a.mucogingival_defect,
            (None, Some(a)) => a.mucogingival_defect,
            (Some(b), None) => b.mucogingival_defect,
            (None, None) => false,
        };
        if mgd_changed {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "mucogingival_defect".to_string(),
                before: before_mgd,
                after: after_mgd,
            });
        }
        let before_plaque = before.map(|reading| flag_label(reading.plaque));
        let after_plaque = after.map(|reading| flag_label(reading.plaque));
        let plaque_changed = match (before, after) {
            (Some(b), Some(a)) => b.plaque != a.plaque,
            (None, Some(a)) => a.plaque,
            (Some(b), None) => b.plaque,
            (None, None) => false,
        };
        if plaque_changed {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "plaque".to_string(),
                before: before_plaque,
                after: after_plaque,
            });
        }
        let before_calculus = before.map(|reading| flag_label(reading.calculus));
        let after_calculus = after.map(|reading| flag_label(reading.calculus));
        let calculus_changed = match (before, after) {
            (Some(b), Some(a)) => b.calculus != a.calculus,
            (None, Some(a)) => a.calculus,
            (Some(b), None) => b.calculus,
            (None, None) => false,
        };
        if calculus_changed {
            changes.push(PerioRevisionChange {
                tooth,
                site: Some(site),
                field: "calculus".to_string(),
                before: before_calculus,
                after: after_calculus,
            });
        }
    }
    let before_mob: BTreeMap<u8, u8> = before_teeth
        .iter()
        .filter_map(|reading| reading.mobility.map(|mobility| (reading.tooth, mobility)))
        .collect();
    let after_mob: BTreeMap<u8, u8> = after_teeth
        .iter()
        .filter_map(|reading| reading.mobility.map(|mobility| (reading.tooth, mobility)))
        .collect();
    let teeth: BTreeSet<u8> = before_mob.keys().chain(after_mob.keys()).copied().collect();
    for tooth in teeth {
        let before = before_mob.get(&tooth).map(|value| value.to_string());
        let after = after_mob.get(&tooth).map(|value| value.to_string());
        if before != after {
            changes.push(PerioRevisionChange {
                tooth,
                site: None,
                field: "mobility".to_string(),
                before,
                after,
            });
        }
    }
    changes
}

fn audit_field_name(change: &PerioRevisionChange) -> String {
    match change.site {
        Some(site) => format!("{}/{} {}", change.tooth, site.as_str(), change.field),
        None => format!("{} {}", change.tooth, change.field),
    }
}

fn write_readings(
    db: &Db,
    request: &CommandRequest,
    change: &ReadingsChange,
    command_id: &Command,
) -> Result<String, PerioError> {
    let (chart_id, patient_id) =
        prepare_readings(db, change.exam_id, change.entries, change.event)?;
    let prior_snapshot = if change.event == ExamEvent::Revise {
        Some((
            stored_sites(db, change.exam_id)?,
            stored_teeth(db, change.exam_id)?,
        ))
    } else {
        None
    };
    let payload = readings_payload(db, change.entries, change.reason)?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &chart_id,
            stream_type: StreamType::PerioExam,
            stream_id: change.exam_id,
            event_type: change.event.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    if let Some((prior_sites, prior_teeth)) = prior_snapshot {
        let after_sites = stored_sites(db, change.exam_id)?;
        let after_teeth = stored_teeth(db, change.exam_id)?;
        let diffs = diff_revision_changes(&prior_sites, &after_sites, &prior_teeth, &after_teeth);
        let audit_changes: Vec<(String, Option<String>, Option<String>)> = diffs
            .iter()
            .map(|diff| {
                (
                    audit_field_name(diff),
                    diff.before.clone(),
                    diff.after.clone(),
                )
            })
            .collect();
        commands::record_field_changes(db, command_id, &audit_changes)?;
    }
    commands::audit_success_with_reason(
        db,
        request,
        change.operation,
        PERIO_EXAM_TABLE,
        change.exam_id,
        Some(&patient_id),
        command_id,
        change.reason,
    )?;
    Ok(change.exam_id.to_string())
}

fn prepare_readings(
    db: &Db,
    exam_id: &str,
    entries: &[PerioEntry],
    event: ExamEvent,
) -> Result<(String, String), PerioError> {
    let (chart_id, exam_on, status) =
        exam_row(db, exam_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
    let state = stored_exam_state(&status)?;
    open_exam(state, event, exam_context(db, exam_id)?)?;
    let owner = writable_chart(db, &chart_id)?;
    require_valid_entries(entries)?;
    require_teeth_present(db, &chart_id, exam_on, entries)?;
    Ok((chart_id, owner.patient_id))
}

fn require_added_replacements(
    db: &Db,
    user_id: &str,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<(), CommandError> {
    let places = places_of(entries);
    let teeth = mobility_teeth_of(entries);
    let authorships = chart_events::perio::authorship_of_sites(db, exam_id, &places, &teeth)?;
    if authorships.is_empty() {
        return Ok(());
    }
    match permissions::missing_on_original(
        db,
        user_id,
        &CORRECT_CHART,
        Original::PerioSites {
            exam_id,
            places: &places,
            teeth: &teeth,
        },
    )? {
        None => Ok(()),
        Some(permission) => Err(CommandError::Forbidden { permission }),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Parts {
    depth_mm: Option<u8>,
    under_threshold: bool,
    bleeding: Option<bool>,
    suppuration: Option<bool>,
    recession_mm: Option<i8>,
    furcation: Option<u8>,
    mobility: Option<u8>,
    mgj_mm: Option<u8>,
    mucogingival_defect: Option<bool>,
    plaque: Option<bool>,
    calculus: Option<bool>,
}

impl Parts {
    fn of(entry: &PerioEntry) -> Result<Parts, PerioError> {
        Ok(Parts {
            depth_mm: entry.depth_mm,
            under_threshold: entry.under_threshold,
            bleeding: entry.bleeding,
            suppuration: entry.suppuration,
            recession_mm: checked_recession(entry.recession_mm)?,
            furcation: entry.furcation,
            mobility: entry.mobility,
            mgj_mm: entry.mgj_mm,
            mucogingival_defect: entry.mucogingival_defect,
            plaque: entry.plaque,
            calculus: entry.calculus,
        })
    }

    fn missing_from(self, reading: Option<&PerioSiteReading>) -> Parts {
        let Some(reading) = reading else {
            return self;
        };
        Parts {
            depth_mm: self
                .depth_mm
                .filter(|_| reading.depth_mm.is_none() && !reading.under_threshold),
            under_threshold: self.under_threshold
                && reading.depth_mm.is_none()
                && !reading.under_threshold,
            bleeding: self.bleeding.filter(|_| !reading.bleeding),
            suppuration: self.suppuration.filter(|_| !reading.suppuration),
            recession_mm: self.recession_mm.filter(|_| reading.recession_mm.is_none()),
            furcation: self.furcation,
            mobility: self.mobility,
            mgj_mm: self.mgj_mm.filter(|_| reading.mgj_mm.is_none()),
            mucogingival_defect: self
                .mucogingival_defect
                .filter(|_| !reading.mucogingival_defect),
            plaque: self.plaque.filter(|_| !reading.plaque),
            calculus: self.calculus.filter(|_| !reading.calculus),
        }
    }

    fn is_empty(self) -> bool {
        self.depth_mm.is_none()
            && !self.under_threshold
            && self.bleeding.is_none()
            && self.suppuration.is_none()
            && self.recession_mm.is_none()
            && self.furcation.is_none()
            && self.mobility.is_none()
            && self.mgj_mm.is_none()
            && self.mucogingival_defect.is_none()
            && self.plaque.is_none()
            && self.calculus.is_none()
    }
}

struct Placement {
    teeth: ToothRange,
    sites: Vec<PerioSite>,
    parts: Parts,
    fills: bool,
}

fn fill_empty_sites(
    db: &Db,
    exam_id: &str,
    entries: &[PerioEntry],
) -> Result<Vec<Placement>, PerioError> {
    let stored: BTreeMap<(u8, PerioSite), PerioSiteReading> = stored_sites(db, exam_id)?
        .into_iter()
        .map(|reading| ((reading.tooth, reading.site), reading))
        .collect();
    let mut placements: Vec<Placement> = Vec::new();
    let mut full_bands: Vec<FilledBand> = Vec::new();
    for entry in entries {
        if !entry.fill_empty_only {
            placements.push(Placement {
                teeth: entry.teeth,
                sites: entry.sites.to_vec(),
                parts: Parts::of(entry)?,
                fills: false,
            });
            continue;
        }
        let start = placements.len();
        let mut full_teeth = Vec::new();
        for tooth in entry.teeth.first..=entry.teeth.last {
            let mut groups: Vec<(Parts, Vec<PerioSite>)> = Vec::new();
            for site in entry.sites {
                let parts = Parts::of(entry)?.missing_from(stored.get(&(tooth, *site)));
                if parts.is_empty() {
                    continue;
                }
                match groups.iter_mut().find(|(group, _)| *group == parts) {
                    Some((_, sites)) => sites.push(*site),
                    None => groups.push((parts, vec![*site])),
                }
            }
            if groups.is_empty() {
                full_teeth.push(tooth);
            }
            for (parts, sites) in groups {
                let next = placements[start..].iter_mut().find(|placed| {
                    placed.teeth.last + 1 == tooth && placed.parts == parts && placed.sites == sites
                });
                match next {
                    Some(placed) => placed.teeth.last = tooth,
                    None => placements.push(Placement {
                        teeth: ToothRange {
                            first: tooth,
                            last: tooth,
                        },
                        sites,
                        parts,
                        fills: true,
                    }),
                }
            }
        }
        if placements.len() == start {
            full_bands.push(FilledBand {
                teeth: full_teeth,
                sites: entry.sites.to_vec(),
            });
        }
    }
    if placements.is_empty() {
        return Err(PerioError::BandFilled { bands: full_bands });
    }
    Ok(placements)
}

fn entry_of(placement: &Placement) -> PerioEntry<'_> {
    PerioEntry {
        teeth: placement.teeth,
        sites: &placement.sites,
        depth_mm: placement.parts.depth_mm,
        bleeding: placement.parts.bleeding,
        suppuration: placement.parts.suppuration,
        recession_mm: placement.parts.recession_mm.map(i64::from),
        fill_empty_only: false,
        under_threshold: placement.parts.under_threshold,
        mobility: placement.parts.mobility,
        furcation: placement.parts.furcation,
        mgj_mm: placement.parts.mgj_mm,
        mucogingival_defect: placement.parts.mucogingival_defect,
        plaque: placement.parts.plaque,
        calculus: placement.parts.calculus,
    }
}

fn placed_entries(placements: &[Placement]) -> Vec<PerioEntry<'_>> {
    placements.iter().map(entry_of).collect()
}

fn replacing_entries(placements: &[Placement]) -> Vec<PerioEntry<'_>> {
    placements
        .iter()
        .filter(|placement| !placement.fills)
        .map(entry_of)
        .collect()
}

fn mobility_teeth_of(entries: &[PerioEntry]) -> Vec<u8> {
    let teeth: BTreeSet<u8> = entries
        .iter()
        .filter(|entry| entry.mobility.is_some())
        .flat_map(|entry| entry.teeth.first..=entry.teeth.last)
        .collect();
    teeth.into_iter().collect()
}

fn places_of(entries: &[PerioEntry]) -> Vec<(u8, PerioSite)> {
    let places: BTreeSet<(u8, PerioSite)> = entries
        .iter()
        .filter(|entry| sets_site_parts(entry))
        .flat_map(|entry| {
            (entry.teeth.first..=entry.teeth.last)
                .flat_map(move |tooth| entry.sites.iter().map(move |site| (tooth, *site)))
        })
        .collect();
    places.into_iter().collect()
}

fn require_valid_entries(entries: &[PerioEntry]) -> Result<(), PerioError> {
    if entries.is_empty() {
        return Err(PerioError::NoEntries);
    }
    entries.iter().try_for_each(require_valid_entry)
}

fn checked_recession(value: Option<i64>) -> Result<Option<i8>, PerioError> {
    value
        .map(|value| {
            if !(i64::from(MIN_RECESSION_MM)..=i64::from(MAX_RECESSION_MM)).contains(&value) {
                return Err(PerioError::RecessionOutOfRange);
            }
            i8::try_from(value).map_err(|_| PerioError::RecessionOutOfRange)
        })
        .transpose()
}

fn sets_site_parts(entry: &PerioEntry) -> bool {
    entry.depth_mm.is_some()
        || entry.under_threshold
        || entry.bleeding.is_some()
        || entry.suppuration.is_some()
        || entry.recession_mm.is_some()
        || entry.furcation.is_some()
        || entry.mgj_mm.is_some()
        || entry.mucogingival_defect.is_some()
        || entry.plaque.is_some()
        || entry.calculus.is_some()
}

fn require_furcation_sites(entry: &PerioEntry) -> Result<(), PerioError> {
    if entry.furcation.is_none() {
        return Ok(());
    }
    for tooth in entry.teeth.first..=entry.teeth.last {
        let allowed = furcation_sites(tooth);
        if entry.sites.iter().any(|site| !allowed.contains(site)) {
            return Err(PerioError::FurcationSiteInvalid { tooth });
        }
    }
    Ok(())
}

fn require_valid_entry(entry: &PerioEntry) -> Result<(), PerioError> {
    let ToothRange { first, last } = entry.teeth;
    if first < FIRST_TOOTH || last > LAST_TOOTH || first > last {
        return Err(PerioError::InvalidToothRange);
    }
    if entry.sites.is_empty() && (sets_site_parts(entry) || entry.mobility.is_none()) {
        return Err(PerioError::NoSites);
    }
    if !sets_site_parts(entry) && entry.mobility.is_none() {
        return Err(PerioError::NothingToSet);
    }
    if entry.fill_empty_only
        && (entry.mobility.is_some()
            || entry.furcation.is_some()
            || entry.mgj_mm.is_some()
            || entry.mucogingival_defect.is_some()
            || entry.plaque.is_some()
            || entry.calculus.is_some())
    {
        return Err(PerioError::FillEmptyOnlyPart);
    }
    if entry
        .mobility
        .is_some_and(|mobility| mobility > MAX_MOBILITY)
    {
        return Err(PerioError::MobilityOutOfRange);
    }
    if entry
        .furcation
        .is_some_and(|furcation| furcation > MAX_FURCATION)
    {
        return Err(PerioError::FurcationOutOfRange);
    }
    if entry.mgj_mm.is_some_and(|mgj_mm| mgj_mm > MAX_MGJ_MM) {
        return Err(PerioError::MgjOutOfRange);
    }
    require_furcation_sites(entry)?;
    if entry.under_threshold && entry.depth_mm.is_some() {
        return Err(PerioError::UnderWithDepth);
    }
    if entry
        .depth_mm
        .is_some_and(|depth_mm| depth_mm > MAX_DEPTH_MM)
    {
        return Err(PerioError::DepthOutOfRange);
    }
    checked_recession(entry.recession_mm)?;
    Ok(())
}

fn require_teeth_present(
    db: &Db,
    chart_id: &str,
    exam_on: NaiveDate,
    entries: &[PerioEntry],
) -> Result<(), PerioError> {
    let state = chart_state::computed_chart_state(db, chart_id, exam_on, None)?;
    let entered: BTreeSet<u8> = entries
        .iter()
        .flat_map(|entry| entry.teeth.first..=entry.teeth.last)
        .collect();
    let missing: Vec<u8> = entered
        .into_iter()
        .filter(|tooth| {
            state
                .tooth(&tooth.to_string())
                .is_some_and(|state| matches!(state.presence, Presence::Missing { .. }))
        })
        .collect();
    if !missing.is_empty() {
        return Err(PerioError::ToothMissing { teeth: missing });
    }
    let readable = readable_teeth_from_state(&state);
    let ineligible = entries
        .iter()
        .flat_map(|entry| entry.teeth.first..=entry.teeth.last)
        .filter(|tooth| !readable.contains_key(tooth))
        .min();
    let Some(tooth) = ineligible else {
        return Ok(());
    };
    let reason = match state.tooth(&tooth.to_string()).map(|state| state.presence) {
        Some(Presence::Pontic) => NoReadingsReason::Pontic,
        _ => NoReadingsReason::Unerupted,
    };
    Err(PerioError::ToothTakesNoReadings { tooth, reason })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToothKind {
    Natural,
    Implant,
}

fn readable_teeth_from_state(state: &chart_state::ChartState) -> BTreeMap<u8, ToothKind> {
    (FIRST_TOOTH..=LAST_TOOTH)
        .filter_map(|tooth| {
            let kind = match state.tooth(&tooth.to_string()).map(|state| state.presence) {
                None | Some(Presence::Erupted) => ToothKind::Natural,
                Some(Presence::Implant) => ToothKind::Implant,
                Some(_) => return None,
            };
            Some((tooth, kind))
        })
        .collect()
}

pub(crate) fn readable_teeth(
    db: &Db,
    chart_id: &str,
    exam_on: NaiveDate,
) -> Result<BTreeMap<u8, ToothKind>, ClinicalError> {
    let state = chart_state::computed_chart_state(db, chart_id, exam_on, None)?;
    Ok(readable_teeth_from_state(&state))
}

fn eligible_teeth(db: &Db, chart_id: &str, exam_on: NaiveDate) -> Result<Vec<u8>, ClinicalError> {
    Ok(readable_teeth(db, chart_id, exam_on)?.into_keys().collect())
}

pub(crate) fn sites_eligible(
    db: &Db,
    chart_id: &str,
    exam_on: NaiveDate,
) -> Result<u32, ClinicalError> {
    let present = eligible_teeth(db, chart_id, exam_on)?.len() as u32;
    Ok(present * PerioSite::ALL.len() as u32)
}

fn sites_assessed(db: &Db, exam_id: &str) -> rusqlite::Result<u32> {
    db.conn()
        .prepare_cached(&format!(
            "SELECT COUNT(*) FROM perio_site WHERE perio_exam_id = ?1 AND {ASSESSED_SITE}"
        ))?
        .query_row([exam_id], |row| row.get(0))
}

fn with_absent_teeth(
    db: &Db,
    exam: Option<PerioExamProjection>,
) -> Result<Option<PerioExamProjection>, ClinicalError> {
    let Some(exam) = exam else {
        return Ok(None);
    };
    let exam_on = parse_date(&exam.exam_on).ok_or(ClinicalError::UnknownPerioExam)?;
    let eligible = eligible_teeth(db, &exam.chart_id, exam_on)?;
    let absent_teeth = (FIRST_TOOTH..=LAST_TOOTH)
        .filter(|tooth| !eligible.contains(tooth))
        .collect();
    Ok(Some(PerioExamProjection {
        absent_teeth,
        ..exam
    }))
}

#[derive(Serialize)]
struct PerioEntryPayload<'a> {
    first_tooth: u8,
    last_tooth: u8,
    sites: Vec<&'a str>,
    depth_mm: Option<u8>,
    under_threshold: bool,
    bleeding: Option<bool>,
    suppuration: Option<bool>,
    recession_mm: Option<i8>,
    mobility: Option<u8>,
    furcation: Option<u8>,
    mgj_mm: Option<u8>,
    mucogingival_defect: Option<bool>,
    plaque: Option<bool>,
    calculus: Option<bool>,
}

fn entry_payloads<'a>(entries: &'a [PerioEntry]) -> Result<Vec<PerioEntryPayload<'a>>, PerioError> {
    entries
        .iter()
        .map(|entry| {
            Ok(PerioEntryPayload {
                first_tooth: entry.teeth.first,
                last_tooth: entry.teeth.last,
                sites: entry.sites.iter().map(|site| site.as_str()).collect(),
                depth_mm: entry.depth_mm,
                under_threshold: entry.under_threshold,
                bleeding: entry.bleeding,
                suppuration: entry.suppuration,
                recession_mm: checked_recession(entry.recession_mm)?,
                mobility: entry.mobility,
                furcation: entry.furcation,
                mgj_mm: entry.mgj_mm,
                mucogingival_defect: entry.mucogingival_defect,
                plaque: entry.plaque,
                calculus: entry.calculus,
            })
        })
        .collect()
}

fn recorded_payload(
    _db: &Db,
    exam_on: NaiveDate,
    entries: &[PerioEntry],
) -> Result<String, PerioError> {
    #[derive(Serialize)]
    struct RecordedPayload<'a> {
        exam_on: String,
        entries: Vec<PerioEntryPayload<'a>>,
    }
    Ok(crate::db::to_json(&RecordedPayload {
        exam_on: date_text(exam_on),
        entries: entry_payloads(entries)?,
    })?)
}

fn readings_payload(
    _db: &Db,
    entries: &[PerioEntry],
    reason: Option<&str>,
) -> Result<String, PerioError> {
    #[derive(Serialize)]
    struct ReadingsPayload<'a> {
        entries: Vec<PerioEntryPayload<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<&'a str>,
    }
    Ok(crate::db::to_json(&ReadingsPayload {
        entries: entry_payloads(entries)?,
        reason,
    })?)
}

pub fn exam_chart(db: &Db, exam_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart_id FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| row.get(0),
        )
        .optional()
}

fn patient_of_exam(db: &Db, exam_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart.patient_id FROM perio_exam \
             JOIN chart ON chart.id = perio_exam.chart_id WHERE perio_exam.id = ?1",
            [exam_id],
            |row| row.get(0),
        )
        .optional()
}

fn exam_row(db: &Db, exam_id: &str) -> rusqlite::Result<Option<(String, NaiveDate, String)>> {
    db.conn()
        .query_row(
            "SELECT chart_id, exam_on, status FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| Ok((row.get(0)?, row.get::<_, SqlDate>(1)?.0, row.get(2)?)),
        )
        .optional()
}

fn finished_exam_on(db: &Db, chart_id: &str, exam_on: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM perio_exam \
         WHERE chart_id = ?1 AND exam_on = ?2 AND status = ?3)",
        params![chart_id, SqlDate(exam_on), ExamState::FINISHED],
        |row| row.get(0),
    )
}

fn live_exam_on(db: &Db, chart_id: &str, exam_on: NaiveDate) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT exam.id FROM perio_exam exam \
                 {created} \
                 WHERE exam.chart_id = ?1 AND exam.exam_on = ?2 AND exam.status <> ?3 \
                 ORDER BY created.position DESC LIMIT 1",
                created =
                    chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id"),
            ),
            params![chart_id, SqlDate(exam_on), ExamState::ENTERED_IN_ERROR],
            |row| row.get(0),
        )
        .optional()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviousExamRule {
    CarrySource,
    Comparison,
}

pub(crate) fn previous_measured_exam(
    db: &Db,
    chart_id: &str,
    before: NaiveDate,
    rule: PreviousExamRule,
) -> Result<Option<String>, ClinicalError> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT exam.id FROM perio_exam exam \
         {created} \
         WHERE exam.chart_id = ?1 AND exam.exam_on < ?2 AND exam.status <> ?3 \
         ORDER BY exam.exam_on DESC, created.position DESC",
        created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id"),
    ))?;
    let candidates = statement
        .query_map(
            params![chart_id, date_text(before), ExamState::ENTERED_IN_ERROR],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for candidate in candidates {
        let qualifies = match rule {
            PreviousExamRule::CarrySource => has_carryable_sites(db, &candidate)?,
            PreviousExamRule::Comparison => has_depth_sites(db, &candidate)?,
        };
        if qualifies {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn exam_summaries(
    db: &Db,
    chart_id: &str,
    on: NaiveDate,
) -> Result<Vec<PerioExamSummary>, ClinicalError> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT exam.id, exam.exam_on, exam.status, \
                (SELECT COUNT(*) FROM perio_site WHERE perio_exam_id = exam.id), \
                (SELECT COUNT(*) FROM perio_site WHERE perio_exam_id = exam.id AND {assessed}) \
         FROM perio_exam exam \
         {created} \
         WHERE exam.chart_id IN ({charts}) \
         ORDER BY exam.exam_on DESC, created.position DESC",
        created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id"),
        assessed = ASSESSED_SITE,
    ))?;
    let rows = statement
        .query_map([chart_id], |row| {
            Ok((
                PerioExamSummary {
                    id: row.get(0)?,
                    exam_on: row.get(1)?,
                    status: row.get(2)?,
                    site_count: row.get(3)?,
                    sites_eligible: 0,
                    sites_assessed: row.get(4)?,
                    coverage: PerioCoverage::Partial,
                    takes_readings: false,
                    carry_source: false,
                },
                row.get::<_, SqlDate>(1)?.0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let day = date_text(on);
    let carry_source_id = previous_measured_exam(db, chart_id, on, PreviousExamRule::CarrySource)?;
    let mut eligible_cache: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    rows.into_iter()
        .map(|(summary, exam_date)| {
            let takes_readings = summary.exam_on == day
                && match ExamState::parse(&summary.status) {
                    Some(state) => exam_lifecycle::transition(
                        state,
                        ExamEvent::AddReadings,
                        exam_context(db, &summary.id)?,
                    )
                    .is_ok(),
                    None => false,
                };
            let sites_eligible = if let Some(&cached) = eligible_cache.get(&exam_date) {
                cached
            } else {
                let loaded = sites_eligible(db, chart_id, exam_date)?;
                eligible_cache.entry(exam_date).or_insert(loaded);
                loaded
            };
            Ok(PerioExamSummary {
                takes_readings,
                carry_source: carry_source_id.as_ref() == Some(&summary.id),
                sites_eligible,
                coverage: PerioCoverage::of(summary.sites_assessed, sites_eligible),
                ..summary
            })
        })
        .collect()
}

pub(crate) fn latest_exam(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<Option<PerioExamProjection>> {
    let exam_id: Option<String> = db
        .conn()
        .prepare_cached(&format!(
            "SELECT exam.id FROM perio_exam exam \
             {created} \
             WHERE exam.chart_id = ?1 AND exam.status <> ?2 \
             ORDER BY exam.exam_on DESC, created.position DESC LIMIT 1",
            created =
                chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id"),
        ))?
        .query_row(params![chart_id, ExamState::ENTERED_IN_ERROR], |row| {
            row.get(0)
        })
        .optional()?;
    match exam_id {
        Some(exam_id) => load_exam(db, &exam_id),
        None => Ok(None),
    }
}

pub(crate) fn load_exam(db: &Db, exam_id: &str) -> rusqlite::Result<Option<PerioExamProjection>> {
    let exam = db
        .conn()
        .query_row(
            "SELECT id, chart_id, exam_on, recorded_at, status, finished_at, last_event_id, \
                    stage, grade, carried_from_exam_id, bone_loss_pct \
             FROM perio_exam WHERE id = ?1",
            [exam_id],
            |row| {
                Ok(PerioExamProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    exam_on: row.get(2)?,
                    recorded_at: row.get(3)?,
                    status: row.get(4)?,
                    finished_at: row.get(5)?,
                    last_event_id: row.get(6)?,
                    revision: 0,
                    stage: row.get(7)?,
                    grade: row.get(8)?,
                    carried_from_exam_id: row.get(9)?,
                    bone_loss_pct: row.get(10)?,
                    sites: Vec::new(),
                    teeth: Vec::new(),
                    carried: Vec::new(),
                    absent_teeth: Vec::new(),
                })
            },
        )
        .optional()?;
    exam.map(|exam| {
        Ok(PerioExamProjection {
            revision: chart_events::perio::exam_revision(db, &exam.id)?,
            sites: stored_sites(db, &exam.id)?,
            teeth: stored_teeth(db, &exam.id)?,
            carried: stored_carried(db, &exam.id)?,
            ..exam
        })
    })
    .transpose()
}

fn stored_sites(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<PerioSiteReading>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT tooth, site, depth_mm, under_threshold, bleeding, suppuration, recession_mm, furcation, mgj_mm, mucogingival_defect, plaque, calculus, author_event_id \
         FROM perio_site WHERE perio_exam_id = ?1",
    )?;
    let mut readings = statement
        .query_map([exam_id], |row| {
            Ok(PerioSiteReading {
                tooth: row.get(0)?,
                site: row.get(1)?,
                depth_mm: row.get(2)?,
                under_threshold: row.get(3)?,
                bleeding: row.get(4)?,
                suppuration: row.get(5)?,
                recession_mm: row.get(6)?,
                furcation: row.get(7)?,
                mgj_mm: row.get(8)?,
                mucogingival_defect: row.get(9)?,
                plaque: row.get(10)?,
                calculus: row.get(11)?,
                author_event_id: row.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    readings.sort_by_key(|reading| (reading.tooth, reading.site));
    Ok(readings)
}

fn stored_carried(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<CarriedSite>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT tooth, site, depth_mm, under_threshold, bleeding, recession_mm \
         FROM perio_carried_site WHERE perio_exam_id = ?1 ORDER BY tooth, site",
    )?;
    let mut carried = statement
        .query_map([exam_id], |row| {
            Ok(CarriedSite {
                tooth: row.get(0)?,
                site: row.get(1)?,
                depth_mm: row.get(2)?,
                under_threshold: row.get(3)?,
                bleeding: row.get(4)?,
                recession_mm: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    carried.sort_by_key(|site| (site.tooth, site.site));
    Ok(carried)
}

fn stored_teeth(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<PerioToothReading>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT tooth, mobility, facial_max_recession_mm, lingual_max_recession_mm, author_event_id \
         FROM perio_tooth \
         WHERE perio_exam_id = ?1 ORDER BY tooth",
    )?;
    statement
        .query_map([exam_id], |row| {
            Ok(PerioToothReading {
                tooth: row.get(0)?,
                mobility: row.get(1)?,
                facial_max_recession_mm: row.get(2)?,
                lingual_max_recession_mm: row.get(3)?,
                author_event_id: row.get(4)?,
            })
        })?
        .collect()
}

pub(crate) fn undo_readings(
    db: &Db,
    request: &CommandRequest,
    command_id: &Command,
    operation: &str,
    added: &UndoableEvent,
    payload: &str,
) -> Result<(), ClinicalError> {
    let (chart_id, _, _) =
        exam_row(db, &added.stream_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
    let owner = writable_chart(db, &chart_id)?;
    let payload: String = db.conn().query_row(
        "SELECT json_set(?1, '$.undone_event_id', ?2)",
        params![payload, added.event_id],
        |row| row.get(0),
    )?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &chart_id,
            stream_type: StreamType::PerioExam,
            stream_id: &added.stream_id,
            event_type: ExamEvent::UndoReadings.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        PERIO_EXAM_TABLE,
        &added.stream_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(())
}

fn open_exam(state: ExamState, event: ExamEvent, ctx: ExamContext) -> Result<(), PerioError> {
    exam_lifecycle::transition(state, event, ctx)
        .map_err(|refusal| PerioError::Clinical(exam_refusal(refusal)))?;
    Ok(())
}

fn stored_exam_state(status: &str) -> Result<ExamState, PerioError> {
    ExamState::parse(status).ok_or(PerioError::Clinical(ClinicalError::UnknownPerioExam))
}

fn exam_context(db: &Db, exam_id: &str) -> rusqlite::Result<ExamContext> {
    let revision_stands: bool = db.conn().query_row(
        "SELECT revision_stands FROM perio_exam WHERE id = ?1",
        [exam_id],
        |row| row.get(0),
    )?;
    let readings_still_stand: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM perio_readings \
         WHERE perio_exam_id = ?1 AND status = ?2)",
        params![exam_id, ReadingsState::ADDED],
        |row| row.get(0),
    )?;
    Ok(ExamContext {
        readings_still_stand,
        revision_stands,
    })
}

fn exam_refusal(refusal: ExamRefusal) -> ClinicalError {
    match refusal {
        ExamRefusal::EnteredInError => ClinicalError::EntryEnteredInError,
        ExamRefusal::ExamFinished => ClinicalError::PerioExamFinished,
        ExamRefusal::AlreadyFinished => ClinicalError::PerioExamAlreadyFinished,
        ExamRefusal::LaterEventStillCounts => ClinicalError::StreamChangedAfterCommand,
        ExamRefusal::AbsentExam | ExamRefusal::AlreadyRecorded => ClinicalError::UnknownPerioExam,
    }
}

pub(crate) fn require_exam_action(
    db: &Db,
    exam_id: &str,
    event: ExamEvent,
) -> Result<(), ClinicalError> {
    let (_, _, status) = exam_row(db, exam_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
    let state = ExamState::parse(&status).ok_or(ClinicalError::UnknownPerioExam)?;
    exam_lifecycle::transition(state, event, exam_context(db, exam_id)?).map_err(exam_refusal)?;
    Ok(())
}

pub(crate) fn require_enter_in_error_allowed(db: &Db, exam_id: &str) -> Result<(), CommandError> {
    require_exam_action(db, exam_id, ExamEvent::EnterInError)?;
    let (_, _, status) = exam_row(db, exam_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
    if status == ExamState::FINISHED && waitlist_policy::forbid_delete_finalized_perio(db)? {
        return Err(PerioError::FinalizedDeleteForbidden.into());
    }
    Ok(())
}

pub(crate) fn exams_created_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<CreatedStream>> {
    let exam_ids = chart_events::perio::exam_ids_created_by(db, command_id)?;
    exam_ids
        .into_iter()
        .map(|exam_id| {
            Ok(CreatedStream {
                stream_type: StreamType::PerioExam.as_str().to_string(),
                stream_id: exam_id.clone(),
                changed_after_command: recording_changed_after(db, &exam_id)?,
            })
        })
        .collect()
}

pub(crate) fn require_recordings_unfinished(
    db: &Db,
    created: &[CreatedStream],
) -> Result<(), ClinicalError> {
    for stream in created
        .iter()
        .filter(|stream| stream.stream_type == StreamType::PerioExam.as_str())
    {
        let (_, _, status) =
            exam_row(db, &stream.stream_id)?.ok_or(ClinicalError::UnknownPerioExam)?;
        if status == ExamState::FINISHED {
            return Err(ClinicalError::PerioExamFinished);
        }
    }
    Ok(())
}

fn recording_changed_after(db: &Db, exam_id: &str) -> rusqlite::Result<bool> {
    let state = match exam_row(db, exam_id)? {
        Some((_, _, status)) => ExamState::parse(&status).ok_or_else(|| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
                Some(format!(
                    "perio exam {exam_id} status is not a lifecycle state"
                )),
            )
        })?,
        None => return Ok(true),
    };
    match exam_lifecycle::transition(state, ExamEvent::UndoRecording, exam_context(db, exam_id)?) {
        Ok(_) => Ok(false),
        Err(ExamRefusal::LaterEventStillCounts) => Ok(true),
        Err(refusal) => Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
            Some(format!(
                "perio recording undo refused unexpectedly: {refusal:?}"
            )),
        )),
    }
}

pub(crate) fn readings_of_command(
    db: &Db,
    command_id: &str,
) -> rusqlite::Result<Vec<UndoableEvent>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT perio_exam_id, event_id FROM perio_readings \
         WHERE command_id = ?1 ORDER BY perio_exam_id",
    )?;
    statement
        .query_map([command_id], |row| {
            Ok(UndoableEvent {
                stream_id: row.get(0)?,
                event_id: row.get(1)?,
            })
        })?
        .collect()
}

pub(crate) fn require_readings_undo(
    db: &Db,
    batches: &[UndoableEvent],
) -> Result<(), ClinicalError> {
    for batch in batches {
        let state = readings_state(db, &batch.event_id)?;
        match readings_lifecycle::transition(state, ReadingsEvent::Undo) {
            Ok(_) => {}
            Err(ReadingsRefusal::AlreadyUndone) => {
                return Err(ClinicalError::ReadingsAlreadyUndone);
            }
            Err(ReadingsRefusal::NotAdded | ReadingsRefusal::AlreadyAdded) => {
                return Err(ClinicalError::CommandCreatedNoClinicalStream);
            }
        }
        require_exam_action(db, &batch.stream_id, ExamEvent::UndoReadings)?;
    }
    Ok(())
}

fn readings_state(db: &Db, event_id: &str) -> rusqlite::Result<ReadingsState> {
    let status: Option<String> = db
        .conn()
        .prepare_cached("SELECT status FROM perio_readings WHERE event_id = ?1")?
        .query_row([event_id], |row| row.get(0))
        .optional()?;
    match status {
        None => Ok(ReadingsState::Absent),
        Some(status) => ReadingsState::parse(&status).ok_or_else(|| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
                Some(format!(
                    "perio readings {event_id} status is not a lifecycle state"
                )),
            )
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SrpDecisionKind {
    Accepted,
    Overridden,
}

impl SrpDecisionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            SrpDecisionKind::Accepted => "accepted",
            SrpDecisionKind::Overridden => "overridden",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "accepted" => Some(SrpDecisionKind::Accepted),
            "overridden" => Some(SrpDecisionKind::Overridden),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrpDecisionRecord {
    pub decision: SrpDecisionKind,
    pub plan_item_id: Option<String>,
    pub override_reason: Option<String>,
    pub decided_by_name: String,
    pub decided_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrpQuadrantRecommendation {
    pub quadrant: PerioQuadrant,
    pub code: String,
    pub qualifying_teeth: Vec<u8>,
    pub qualifying_tooth_count: u32,
    pub decision: Option<SrpDecisionRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SrpDecisionInput<'a> {
    pub chart_id: &'a str,
    pub exam_id: &'a str,
    pub quadrant: PerioQuadrant,
    pub decision: SrpDecisionKind,
    pub override_reason: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrpDecisionOutcome {
    pub decision_id: String,
    pub plan_item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerioMaintenanceStatus {
    pub active_perio: bool,
    pub recommended_code: Option<String>,
    pub latest_srp_on: Option<NaiveDate>,
    pub maintenance_payable_on: Option<NaiveDate>,
    pub wait_weeks: i64,
    pub recall_default_months: i64,
}

fn measured_cal_sites(exam: &PerioExamProjection) -> Vec<MeasuredCalSite> {
    exam.sites
        .iter()
        .filter(|reading| !exam.absent_teeth.contains(&reading.tooth))
        .filter_map(|reading| {
            reading.cal_mm().map(|cal_mm| MeasuredCalSite {
                tooth: reading.tooth,
                cal_mm,
            })
        })
        .collect()
}

fn stored_srp_decisions(
    db: &Db,
    exam_id: &str,
) -> rusqlite::Result<BTreeMap<PerioQuadrant, SrpDecisionRecord>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT decision.quadrant, decision.decision, decision.plan_item_id, \
                decision.override_reason, user.name, decision.decided_at \
         FROM perio_srp_decision decision \
         JOIN user ON user.id = decision.decided_by \
         WHERE decision.exam_id = ?1",
    )?;
    let rows = statement
        .query_map([exam_id], |row| {
            let quadrant_text: String = row.get(0)?;
            let decision_text: String = row.get(1)?;
            let quadrant = PerioQuadrant::parse(&quadrant_text).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(0, quadrant_text, rusqlite::types::Type::Text)
            })?;
            let decision = SrpDecisionKind::parse(&decision_text).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(1, decision_text, rusqlite::types::Type::Text)
            })?;
            Ok((
                quadrant,
                SrpDecisionRecord {
                    decision,
                    plan_item_id: row.get(2)?,
                    override_reason: row.get(3)?,
                    decided_by_name: row.get(4)?,
                    decided_at: row.get(5)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().collect())
}

fn srp_recommendations_for_exam(
    db: &Db,
    exam: &PerioExamProjection,
) -> rusqlite::Result<Vec<SrpQuadrantRecommendation>> {
    if exam.status != ExamState::FINISHED {
        return Ok(Vec::new());
    }
    let proposals = perio_rules::srp_quadrant_proposals(&measured_cal_sites(exam));
    if proposals.is_empty() {
        return Ok(Vec::new());
    }
    let decisions = stored_srp_decisions(db, &exam.id)?;
    Ok(proposals
        .into_iter()
        .map(|proposal| {
            let qualifying_tooth_count = proposal.qualifying_teeth.len() as u32;
            let decision = decisions.get(&proposal.quadrant).cloned();
            SrpQuadrantRecommendation {
                quadrant: proposal.quadrant,
                code: SRP_CODE.to_string(),
                qualifying_teeth: proposal.qualifying_teeth,
                qualifying_tooth_count,
                decision,
            }
        })
        .collect())
}

pub fn decide_srp_recommendation(
    db: &Db,
    request: &CommandRequest,
    input: &SrpDecisionInput,
) -> Result<SrpDecisionOutcome, CommandError> {
    let patient_id = patient_of_chart(db, input.chart_id)?;
    let decision_id = commands::run_refusable_all(
        db,
        DECIDE_SRP_RECOMMENDATION,
        request,
        &[WRITE_PLANS, VIEW_CHART],
        patient_id.as_deref(),
        |db, command_id| write_srp_decision(db, request, input, command_id),
    )?;
    let plan_item_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT plan_item_id FROM perio_srp_decision WHERE id = ?1",
            [&decision_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(SrpDecisionOutcome {
        decision_id,
        plan_item_id,
    })
}

fn srp_code_id_for_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    let practice_id: String = db.conn().query_row(
        "SELECT patient.practice_id FROM chart \
         JOIN patient ON patient.id = chart.patient_id WHERE chart.id = ?1",
        [chart_id],
        |row| row.get(0),
    )?;
    db.conn()
        .query_row(
            "SELECT id FROM procedurecode \
             WHERE practice_id = ?1 AND (UPPER(code) = 'D4341' OR history_kind = 'srp') \
             ORDER BY CASE WHEN UPPER(code) = 'D4341' THEN 0 ELSE 1 END, id \
             LIMIT 1",
            [&practice_id],
            |row| row.get(0),
        )
        .optional()
}

fn write_srp_decision(
    db: &Db,
    request: &CommandRequest,
    input: &SrpDecisionInput,
    command_id: &Command,
) -> Result<String, PerioError> {
    let owner = writable_chart(db, input.chart_id)?;
    let loaded = load_exam(db, input.exam_id)?
        .filter(|exam| exam.chart_id == input.chart_id)
        .ok_or(ClinicalError::UnknownPerioExam)?;
    if loaded.status != ExamState::FINISHED {
        return Err(PerioError::ExamNotFinished);
    }
    let exam = with_absent_teeth(db, Some(loaded))?.ok_or(ClinicalError::UnknownPerioExam)?;
    let proposal = perio_rules::srp_quadrant_proposals(&measured_cal_sites(&exam))
        .into_iter()
        .find(|candidate| candidate.quadrant == input.quadrant)
        .ok_or(PerioError::QuadrantNotRecommended)?;
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM perio_srp_decision WHERE exam_id = ?1 AND quadrant = ?2)",
        params![input.exam_id, input.quadrant.as_str()],
        |row| row.get(0),
    )?;
    if exists {
        return Err(PerioError::SrpDecisionAlreadyRecorded);
    }
    let (plan_item_id, override_reason) = match input.decision {
        SrpDecisionKind::Accepted => {
            let code_id = srp_code_id_for_chart(db, input.chart_id)?
                .ok_or(PerioError::SrpCodeNotConfigured)?;
            let item = PlannedItem {
                procedure_code_id: &code_id,
                phase: 1,
                target: Some(AnatomicalTargetInput {
                    numbering_system: Some("universal"),
                    tooth: None,
                    surfaces: None,
                    region_kind: Some("quadrant"),
                    region: Some(input.quadrant.anatomical_region()),
                }),
                material: None,
                alloy: None,
            };
            let item_id = plans::append_chart_plan_item_without_audit(
                db,
                input.chart_id,
                SRP_PLAN_LABEL,
                &item,
                command_id,
            )?;
            (Some(item_id), None)
        }
        SrpDecisionKind::Overridden => {
            let trimmed = input
                .override_reason
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .ok_or(PerioError::OverrideReasonRequired)?;
            (None, Some(trimmed.to_string()))
        }
    };
    let decision_id = new_ulid(db)?;
    let decided_at = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO perio_srp_decision \
         (id, exam_id, chart_id, quadrant, qualifying_tooth_count, decision, \
          plan_item_id, override_reason, decided_by, decided_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            &decision_id,
            input.exam_id,
            input.chart_id,
            input.quadrant.as_str(),
            proposal.qualifying_teeth.len() as i64,
            input.decision.as_str(),
            plan_item_id.as_deref(),
            override_reason.as_deref(),
            request.user_id,
            decided_at,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        DECIDE_SRP_RECOMMENDATION,
        PERIO_SRP_DECISION_TABLE,
        &decision_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(decision_id)
}

pub(crate) fn latest_staged_diagnosis_summary(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<Option<String>> {
    let created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id");
    let row: Option<(i64, String, String)> = db
        .conn()
        .query_row(
            &format!(
                "SELECT exam.stage, exam.grade, exam.exam_on \
                 FROM perio_exam exam \
                 {created} \
                 WHERE exam.chart_id = ?1 \
                   AND exam.status <> ?2 \
                   AND exam.stage IS NOT NULL \
                   AND exam.grade IS NOT NULL \
                 ORDER BY exam.exam_on DESC, created.position DESC \
                 LIMIT 1"
            ),
            params![chart_id, ExamState::ENTERED_IN_ERROR],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(stage, grade, exam_on)| {
        u8::try_from(stage)
            .ok()
            .and_then(|stage| perio_rules::format_stage_grade(stage, &grade, &exam_on))
    }))
}

fn has_active_perio_diagnosis(db: &Db, chart_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM perio_exam \
         WHERE chart_id = ?1 AND status <> ?2 AND stage IS NOT NULL)",
        params![chart_id, ExamState::ENTERED_IN_ERROR],
        |row| row.get(0),
    )
}

pub(crate) fn latest_completed_srp_on(
    db: &Db,
    chart_id: &str,
    as_of: NaiveDate,
) -> rusqlite::Result<Option<NaiveDate>> {
    db.conn().query_row(
        "SELECT MAX(procedure.service_date) \
             FROM procedure \
             JOIN procedurecode code ON code.id = procedure.procedure_code_id \
             WHERE procedure.chart_id = ?1 \
               AND procedure.status = ?2 \
               AND procedure.service_date <= ?3 \
               AND (code.history_kind = 'srp' \
                    OR UPPER(code.code) IN ('D4341', 'D4342', 'DEMO-SCAL'))",
        params![chart_id, COMPLETED_STATUS, SqlDate(as_of)],
        |row| Ok(row.get::<_, Option<SqlDate>>(0)?.map(|day| day.0)),
    )
}

fn primary_plan_wait_weeks(db: &Db, chart_id: &str, on: NaiveDate) -> rusqlite::Result<i64> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT plan.perio_maintenance_wait_weeks \
             FROM coverage \
             JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             WHERE coverage.chart_id = ?1 \
               AND coverage.effective_from <= ?2 \
               AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
             ORDER BY CASE coverage.ordinal WHEN 'primary' THEN 0 ELSE 1 END, coverage.id \
             LIMIT 1",
            params![chart_id, SqlDate(on)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or(DEFAULT_SRP_MAINTENANCE_WAIT_WEEKS))
}

pub(crate) fn perio_maintenance_status(
    db: &Db,
    chart_id: &str,
    as_of: NaiveDate,
    include_payer_terms: bool,
) -> rusqlite::Result<PerioMaintenanceStatus> {
    let active_perio_diagnosis = has_active_perio_diagnosis(db, chart_id)?;
    let latest_srp_on = latest_completed_srp_on(db, chart_id, as_of)?;
    let wait_weeks = if include_payer_terms {
        primary_plan_wait_weeks(db, chart_id, as_of)?
    } else {
        DEFAULT_SRP_MAINTENANCE_WAIT_WEEKS
    };
    let advice = perio_rules::evaluate_perio_maintenance(&PerioMaintenanceContext {
        active_perio_diagnosis,
        latest_srp_on,
        wait_weeks,
    });
    Ok(PerioMaintenanceStatus {
        active_perio: advice.active_perio,
        recommended_code: advice.recommended_code.map(str::to_string),
        latest_srp_on: advice.latest_srp_on,
        maintenance_payable_on: advice.maintenance_payable_on,
        wait_weeks: advice.wait_weeks,
        recall_default_months: advice.recall_default_months,
    })
}

pub(crate) fn procedure_warnings(
    db: &Db,
    chart_id: &str,
    procedure_code_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Vec<String>> {
    let code_row: Option<(String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT code, history_kind FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((code, history_kind)) = code_row else {
        return Ok(Vec::new());
    };
    let context = PerioMaintenanceContext {
        active_perio_diagnosis: has_active_perio_diagnosis(db, chart_id)?,
        latest_srp_on: latest_completed_srp_on(db, chart_id, service_date)?,
        wait_weeks: primary_plan_wait_weeks(db, chart_id, service_date)?,
    };
    Ok(perio_rules::procedure_perio_warnings(
        &code,
        history_kind.as_deref(),
        service_date,
        &context,
    )
    .into_iter()
    .map(|warning| warning.message().to_string())
    .collect())
}

pub(crate) fn d4910_claim_line_warning(
    db: &Db,
    chart_id: &str,
    insurance_plan_id: &str,
    procedure_code_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<String>> {
    let code: Option<String> = db
        .conn()
        .query_row(
            "SELECT code FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(code) = code else {
        return Ok(None);
    };
    if !perio_rules::is_perio_maintenance_code(&code) {
        return Ok(None);
    }
    let Some(latest_srp_on) = latest_completed_srp_on(db, chart_id, service_date)? else {
        return Ok(None);
    };
    let wait_weeks: i64 = db.conn().query_row(
        "SELECT perio_maintenance_wait_weeks FROM insurance_plan WHERE id = ?1",
        [insurance_plan_id],
        |row| row.get(0),
    )?;
    let context = PerioMaintenanceContext {
        active_perio_diagnosis: false,
        latest_srp_on: Some(latest_srp_on),
        wait_weeks,
    };
    Ok(
        perio_rules::procedure_perio_warnings(&code, None, service_date, &context)
            .into_iter()
            .next()
            .map(|warning| warning.message().to_string()),
    )
}

fn exam_for_service_date(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<PerioExamProjection>> {
    let created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id");
    let exam_id: Option<String> = db
        .conn()
        .query_row(
            &format!(
                "SELECT exam.id FROM perio_exam exam \
                 {created} \
                 WHERE exam.chart_id = ?1 \
                   AND exam.status <> ?2 \
                   AND exam.exam_on <= ?3 \
                   AND EXISTS (SELECT 1 FROM perio_site site WHERE site.perio_exam_id = exam.id) \
                 ORDER BY exam.exam_on DESC, created.position DESC \
                 LIMIT 1"
            ),
            params![chart_id, ExamState::ENTERED_IN_ERROR, SqlDate(service_date)],
            |row| row.get(0),
        )
        .optional()?;
    match exam_id {
        Some(id) => load_exam(db, &id),
        None => Ok(None),
    }
}

fn format_perio_chart_document(db: &Db, exam: &PerioExamProjection) -> rusqlite::Result<String> {
    let patient_name: String = db.conn().query_row(
        "SELECT person.first_name || ' ' || person.last_name \
         FROM chart JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE chart.id = ?1",
        [&exam.chart_id],
        |row| row.get(0),
    )?;
    let mut lines = vec![
        String::from("PERIODONTAL CHART"),
        format!("Patient: {patient_name}"),
        format!("Exam Date: {}", exam.exam_on),
        format!("Status: {}", exam.status),
    ];
    if let (Some(stage), Some(grade)) = (exam.stage, exam.grade)
        && let Some(summary) = perio_rules::format_stage_grade(stage, grade.as_str(), &exam.exam_on)
    {
        lines.push(format!("Diagnosis: {summary}"));
    }
    let mobility_by_tooth: BTreeMap<u8, u8> = exam
        .teeth
        .iter()
        .filter_map(|entry| entry.mobility.map(|mobility| (entry.tooth, mobility)))
        .collect();
    let teeth: BTreeSet<u8> = exam.sites.iter().map(|site| site.tooth).collect();
    for tooth in teeth {
        let quadrant = PerioQuadrant::of_tooth(tooth)
            .map(PerioQuadrant::as_str)
            .unwrap_or("?");
        let mut site_parts = Vec::new();
        let mut bop_sites = Vec::new();
        let mut furcation_parts = Vec::new();
        for site in PerioSite::ALL {
            if let Some(reading) = exam
                .sites
                .iter()
                .find(|candidate| candidate.tooth == tooth && candidate.site == site)
            {
                let pd = match (reading.depth_mm, reading.under_threshold) {
                    (Some(mm), _) => format!("{mm}"),
                    (None, true) => String::from("<=3"),
                    (None, false) => String::from("-"),
                };
                let gm = reading
                    .recession_mm
                    .map_or_else(|| String::from("-"), |mm| format!("{mm}"));
                let cal = reading
                    .cal_mm()
                    .map_or_else(|| String::from("-"), |mm| format!("{mm}"));
                site_parts.push(format!("{}={pd}/{gm}(CAL={cal})", site.as_str()));
                if reading.bleeding {
                    bop_sites.push(site.as_str());
                }
                if let Some(grade) = reading.furcation {
                    furcation_parts.push(format!("{}:{grade}", site.as_str()));
                }
            }
        }
        let mut row = format!("Tooth #{tooth} ({quadrant}): {}", site_parts.join(" "));
        if !bop_sites.is_empty() {
            row.push_str(&format!(" | BOP={}", bop_sites.join(",")));
        }
        if let Some(mobility) = mobility_by_tooth.get(&tooth) {
            row.push_str(&format!(" | Mobility={mobility}"));
        }
        if !furcation_parts.is_empty() {
            row.push_str(&format!(" | Furcation={}", furcation_parts.join(",")));
        }
        lines.push(row);
    }
    Ok(format!("{}\n", lines.join("\n")))
}

pub(crate) fn auto_attach_perio_chart_document(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
    command_id: &Command,
) -> Result<Option<String>, DocumentError> {
    let Some(exam) = exam_for_service_date(db, chart_id, service_date)? else {
        return Ok(None);
    };
    let content = format_perio_chart_document(db, &exam)?;
    let folder = documents::chart_document_folder(db, chart_id)?;
    let short_event = &exam.last_event_id[exam.last_event_id.len().saturating_sub(8)..];
    let relative_path = format!("{folder}/perio-chart-{}-{short_event}.txt", exam.exam_on);
    let tooth_strings: Vec<String> = exam
        .sites
        .iter()
        .map(|site| site.tooth)
        .collect::<BTreeSet<u8>>()
        .into_iter()
        .map(|tooth| tooth.to_string())
        .collect();
    let tooth_refs: Vec<&str> = tooth_strings.iter().map(String::as_str).collect();
    let acquired_on = parse_date(&exam.exam_on).or(Some(service_date));
    let registered = documents::append_generated_document(
        db,
        &NewDocument {
            chart_id,
            relative_path: &relative_path,
            kind: DocumentKind::PerioChart,
            teeth: &tooth_refs,
            procedure_id: None,
            provider_id: None,
            acquired_on,
        },
        content.as_bytes(),
        command_id,
    )?;
    Ok(Some(registered.document_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lifecycle_actions(state: ExamState, forbid_delete_finalized: bool) -> Vec<ExamEvent> {
        let mut actions = exam_lifecycle::allowed_actions(
            state,
            ExamContext {
                readings_still_stand: false,
                revision_stands: false,
            },
        );
        if state == ExamState::Finished && forbid_delete_finalized {
            actions.retain(|action| *action != ExamEvent::EnterInError);
        }
        actions
    }

    #[test]
    fn recorded_exam_has_no_finish_or_enter_in_error_refusal() {
        let actions = lifecycle_actions(ExamState::Recorded, true);
        assert_eq!(
            ExamActionRefusal::for_finish(ExamState::RECORDED, &actions),
            None
        );
        assert_eq!(
            ExamActionRefusal::for_enter_in_error(ExamState::RECORDED, &actions),
            None
        );
    }

    #[test]
    fn finished_exam_refuses_finish_and_respects_finalized_delete_policy() {
        let deletable = lifecycle_actions(ExamState::Finished, false);
        assert_eq!(
            ExamActionRefusal::for_finish(ExamState::FINISHED, &deletable),
            Some(ExamActionRefusal::AlreadyFinished)
        );
        assert_eq!(
            ExamActionRefusal::for_enter_in_error(ExamState::FINISHED, &deletable),
            None
        );

        let protected = lifecycle_actions(ExamState::Finished, true);
        assert_eq!(
            ExamActionRefusal::for_finish(ExamState::FINISHED, &protected),
            Some(ExamActionRefusal::AlreadyFinished)
        );
        assert_eq!(
            ExamActionRefusal::for_enter_in_error(ExamState::FINISHED, &protected),
            Some(ExamActionRefusal::FinalizedDeleteForbidden)
        );
    }

    #[test]
    fn entered_in_error_exam_refuses_both_finish_and_enter_in_error() {
        let actions = lifecycle_actions(ExamState::EnteredInError, false);
        assert_eq!(
            ExamActionRefusal::for_finish(ExamState::ENTERED_IN_ERROR, &actions),
            Some(ExamActionRefusal::AlreadyInError)
        );
        assert_eq!(
            ExamActionRefusal::for_enter_in_error(ExamState::ENTERED_IN_ERROR, &actions),
            Some(ExamActionRefusal::AlreadyInError)
        );
    }
}
