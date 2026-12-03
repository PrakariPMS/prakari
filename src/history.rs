use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, NewEvent, Provenance, StreamType};
use crate::clinical::{
    ClinicalError, patient_of_chart, require_appointment_on_chart, writable_chart,
};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::patients;
use crate::permissions::{Access, Permission};

const RECORD_ALLERGY: &str = "record_allergy";
const RECORD_MEDICATION: &str = "record_medication";
const RECORD_PROBLEM: &str = "record_problem";
const RECORD_RISK_FLAG: &str = "record_risk_flag";
const RECORD_VITAL_SIGN: &str = "record_vital_sign";
const PREMED_TAKEN: &str = "premed_taken";
const REVIEW_HISTORY: &str = "review_history";
const ACKNOWLEDGE_HISTORY: &str = "acknowledge_history";
const ACKNOWLEDGMENT_TABLE: &str = "medical_history_acknowledgment";
pub(crate) const RECORDED_EVENT: &str = "recorded";
pub(crate) const REVISED_EVENT: &str = "revised";
pub(crate) const ENTERED_IN_ERROR_EVENT: &str = "entered_in_error";
pub(crate) const INACTIVATED_EVENT: &str = "inactivated";
const TAKEN_EVENT: &str = "taken";
const EMPTY_PAYLOAD: &str = "{}";
const REVIEWED_EVENT: &str = "reviewed";
pub(crate) const ACTIVE_STATUS: &str = "active";
pub(crate) const ENTERED_IN_ERROR_STATUS: &str = "entered_in_error";
pub(crate) const INACTIVE_STATUS: &str = "inactive";
const PREMEDICATION_FLAG: &str = "premedication";
const ASA_FLAG: &str = "asa";
const TOBACCO_FLAG: &str = "tobacco";
const DIABETES_FLAG: &str = "diabetes";
const TOBACCO_LEVELS: [&str; 4] = ["never", "former", "<10/day", "10+/day"];
const DIABETES_NONE: &str = "none";
const HBA1C_UNKNOWN: &str = "hba1c unknown";
const HBA1C_RANGE: std::ops::RangeInclusive<f64> = 3.0..=20.0;
const RISK_FLAGS: [&str; 9] = [
    ASA_FLAG,
    "pregnancy",
    PREMEDICATION_FLAG,
    "anticoagulant",
    "bisphosphonate",
    "immunosuppression",
    "prosthetic_joint",
    TOBACCO_FLAG,
    DIABETES_FLAG,
];
const ASA_CLASSES: [&str; 6] = ["I", "II", "III", "IV", "V", "VI"];
const SYSTOLIC_RANGE: std::ops::RangeInclusive<u32> = 50..=300;
const DIASTOLIC_RANGE: std::ops::RangeInclusive<u32> = 20..=200;
const PULSE_RANGE: std::ops::RangeInclusive<u32> = 20..=250;
const ALLERGY_LIST: &str = "allergy";
const OFFICE_CHART_ROLE: &str = "office";
const IMPORTED_CHART_ROLE: &str = "imported";
const ACTIVE_RECORD_STATE: &str = "active";
const REASON_FIELD: &str = "reason";
const SOURCE_EVENT_FIELD: &str = "source_event_id";
const SCHEMA_VERSION: i64 = 1;
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const ALLERGY_STATUS: &str = "allergy_status";
const CHART_HISTORY: &str = "chart_history";
const MEDICAL_HISTORY: &str = "medical_history";
const CHART_HEADER: &str = "chart_header";
const STORED_ENTRY: &str = "stored_entry";
const REPLAY_ENTRY: &str = "replay_entry";
const VIEW_CHART_SUMMARY: Access = Access {
    permission: Permission::ChartViewSummary,
    office_id: None,
};
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryKind {
    Allergy,
    Medication,
    Problem,
    RiskFlag,
    VitalSign,
}

impl HistoryKind {
    fn operation(self) -> &'static str {
        match self {
            HistoryKind::Allergy => RECORD_ALLERGY,
            HistoryKind::Medication => RECORD_MEDICATION,
            HistoryKind::Problem => RECORD_PROBLEM,
            HistoryKind::RiskFlag => RECORD_RISK_FLAG,
            HistoryKind::VitalSign => RECORD_VITAL_SIGN,
        }
    }

    pub(crate) fn stream_type(self) -> StreamType {
        match self {
            HistoryKind::Allergy => StreamType::Allergy,
            HistoryKind::Medication => StreamType::Medication,
            HistoryKind::Problem => StreamType::Problem,
            HistoryKind::RiskFlag => StreamType::RiskFlag,
            HistoryKind::VitalSign => StreamType::VitalSign,
        }
    }

    pub(crate) fn table(self) -> &'static str {
        match self {
            HistoryKind::Allergy => "allergy",
            HistoryKind::Medication => "medication",
            HistoryKind::Problem => "problem",
            HistoryKind::RiskFlag => "risk_flag",
            HistoryKind::VitalSign => "vital_sign",
        }
    }

    pub(crate) fn name_column(self) -> &'static str {
        match self {
            HistoryKind::Allergy => "allergen",
            HistoryKind::Medication | HistoryKind::Problem => "name",
            HistoryKind::RiskFlag => "flag",
            HistoryKind::VitalSign => "blood_pressure",
        }
    }

    pub(crate) fn detail_column(self) -> &'static str {
        match self {
            HistoryKind::Allergy => "reaction",
            HistoryKind::Medication => "dosage",
            HistoryKind::Problem => "note",
            HistoryKind::RiskFlag => "detail",
            HistoryKind::VitalSign => "pulse",
        }
    }

    fn source_column(self, qualified: bool) -> &'static str {
        match (self, qualified) {
            (HistoryKind::Medication, false) => "source",
            (HistoryKind::Medication, true) => "entry.source",
            _ => "NULL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HistoryState {
    Active,
    Inactive,
    EnteredInError,
}

impl HistoryState {
    pub const ALL: [HistoryState; 3] = [Self::Active, Self::Inactive, Self::EnteredInError];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => ACTIVE_STATUS,
            Self::Inactive => INACTIVE_STATUS,
            Self::EnteredInError => ENTERED_IN_ERROR_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == stored)
    }

    pub fn is_active(self) -> bool {
        match self {
            Self::Active => true,
            Self::Inactive | Self::EnteredInError => false,
        }
    }
}

pub(crate) fn read_state(stored: &str) -> rusqlite::Result<HistoryState> {
    HistoryState::parse(stored).ok_or_else(|| lifecycle_error(UnknownHistoryState))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HistoryEvent {
    Recorded,
    CopiedFromImport,
    Revised,
    EnteredInError,
    Inactivated,
    Taken,
}

impl HistoryEvent {
    pub const ALL: [HistoryEvent; 6] = [
        Self::Recorded,
        Self::CopiedFromImport,
        Self::Revised,
        Self::EnteredInError,
        Self::Inactivated,
        Self::Taken,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => RECORDED_EVENT,
            Self::CopiedFromImport => chart_events::COPIED_FROM_IMPORT_EVENT,
            Self::Revised => REVISED_EVENT,
            Self::EnteredInError => ENTERED_IN_ERROR_EVENT,
            Self::Inactivated => INACTIVATED_EVENT,
            Self::Taken => TAKEN_EVENT,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == stored)
    }

    fn entry_action(self) -> Option<EntryAction> {
        match self {
            Self::Revised => Some(EntryAction::Revise),
            Self::EnteredInError => Some(EntryAction::EnterInError),
            Self::Inactivated => Some(EntryAction::Inactivate),
            Self::Recorded | Self::CopiedFromImport | Self::Taken => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryCtx {
    pub kind: HistoryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRefusal {
    NoEntry,
    AlreadyRecorded,
    NotRiskFlag,
    EnteredInError,
    Inactive,
}

impl std::fmt::Display for HistoryRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NoEntry => "no history entry",
            Self::AlreadyRecorded => "history entry already recorded",
            Self::NotRiskFlag => "only a risk flag can be taken",
            Self::EnteredInError => "history entry entered in error",
            Self::Inactive => "history entry inactive",
        })
    }
}

impl std::error::Error for HistoryRefusal {}

impl From<HistoryRefusal> for ClinicalError {
    fn from(refusal: HistoryRefusal) -> Self {
        match refusal {
            HistoryRefusal::NoEntry
            | HistoryRefusal::AlreadyRecorded
            | HistoryRefusal::NotRiskFlag => ClinicalError::UnknownHistoryEntry,
            HistoryRefusal::EnteredInError => ClinicalError::EntryEnteredInError,
            HistoryRefusal::Inactive => ClinicalError::EntryInactive,
        }
    }
}

pub fn transition(
    state: Option<HistoryState>,
    event: HistoryEvent,
    ctx: HistoryCtx,
) -> Result<HistoryState, HistoryRefusal> {
    use HistoryEvent as Event;
    use HistoryState as State;
    match (state, event) {
        (None, Event::Recorded | Event::CopiedFromImport) => Ok(State::Active),
        (None, _) => Err(HistoryRefusal::NoEntry),
        (Some(_), Event::Recorded | Event::CopiedFromImport) => {
            Err(HistoryRefusal::AlreadyRecorded)
        }
        (Some(State::EnteredInError), _) => Err(HistoryRefusal::EnteredInError),
        (Some(State::Active), Event::Revised) => Ok(State::Active),
        (Some(State::Active), Event::EnteredInError) => Ok(State::EnteredInError),
        (Some(State::Active), Event::Inactivated) => Ok(State::Inactive),
        (Some(State::Active), Event::Taken) if ctx.kind == HistoryKind::RiskFlag => {
            Ok(State::Active)
        }
        (Some(State::Active), Event::Taken) => Err(HistoryRefusal::NotRiskFlag),
        (Some(State::Inactive), Event::EnteredInError) => Ok(State::EnteredInError),
        (Some(State::Inactive), Event::Revised | Event::Inactivated | Event::Taken) => {
            Err(HistoryRefusal::Inactive)
        }
    }
}

pub fn allowed_actions(state: HistoryState, ctx: HistoryCtx) -> Vec<EntryAction> {
    HistoryEvent::ALL
        .into_iter()
        .filter(|event| transition(Some(state), *event, ctx).is_ok())
        .filter_map(HistoryEvent::entry_action)
        .collect()
}

pub(crate) fn lifecycle_error(
    error: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[derive(Debug)]
pub(crate) struct UnknownHistoryState;

impl std::fmt::Display for UnknownHistoryState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("history entry status is not a built lifecycle state")
    }
}

impl std::error::Error for UnknownHistoryState {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryDetails<'a> {
    pub name: &'a str,
    pub detail: Option<&'a str>,
    pub source: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryAction<'a> {
    Record {
        chart_id: &'a str,
        details: EntryDetails<'a>,
    },
    Revise {
        id: &'a str,
        details: EntryDetails<'a>,
        reason: &'a str,
    },
    EnteredInError {
        id: &'a str,
        reason: &'a str,
    },
    Inactivated {
        id: &'a str,
        reason: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllergyAction<'a> {
    Entry(HistoryAction<'a>),
    NoKnownAllergies { chart_id: &'a str },
}

struct StreamEvent<'a> {
    chart_id: &'a str,
    stream_id: &'a str,
    event_type: &'a str,
    payload: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryProjection {
    pub id: String,
    pub chart_id: String,
    pub name: String,
    pub detail: Option<String>,
    pub source: Option<String>,
    pub status: String,
    pub last_event_id: String,
}

impl EntryProjection {
    fn is_active(&self) -> bool {
        HistoryState::parse(&self.status).is_some_and(HistoryState::is_active)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartHistoryEntry {
    pub entry: EntryProjection,
    pub provenance: Provenance,
    pub recorded_at: String,
    pub recorded_on: NaiveDate,
    pub recorded_by: String,
}

pub(crate) struct EntryStart<'a> {
    pub(crate) chart_id: &'a str,
    pub(crate) event_type: &'a str,
    pub(crate) details: EntryDetails<'a>,
    pub(crate) source_event_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryAction {
    Revise,
    EnterInError,
    Inactivate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupersededVersion {
    pub name: String,
    pub detail: Option<String>,
    pub source: Option<String>,
    pub superseded_at: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRecord {
    pub listed: ChartHistoryEntry,
    pub superseded: Vec<SupersededVersion>,
    pub allowed_actions: Vec<EntryAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastReview {
    pub user_name: String,
    pub recorded_at: String,
    pub lists: Vec<String>,
    pub patient_confirmed: bool,
    pub at_visit: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ReviewDetails<'a> {
    pub lists: &'a [HistoryKind],
    pub patient_confirmed: bool,
    pub appointment_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryAcknowledgmentDetails<'a> {
    pub signer_name: &'a str,
    pub signer_person_id: Option<&'a str>,
    pub signed_on: Option<NaiveDate>,
    pub appointment_id: Option<&'a str>,
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicalHistoryAcknowledgment {
    pub id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub signer_name: String,
    pub signer_person_id: Option<String>,
    pub signed_on: NaiveDate,
    pub acknowledged_at: String,
    pub recorded_by_user_id: String,
    pub recorded_by_name: String,
    pub at_visit: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicalHistory {
    pub allergy_status: AllergyStatus,
    pub last_review: Option<LastReview>,
    pub allergies: Vec<HistoryRecord>,
    pub medications: Vec<HistoryRecord>,
    pub risk_flags: Vec<HistoryRecord>,
    pub vitals: Vec<HistoryRecord>,
    pub premed_taken_today: Option<PremedTaken>,
    pub acknowledgments: Vec<MedicalHistoryAcknowledgment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PremedTaken {
    pub user_name: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllergyStatus {
    UnknownHistory,
    NoKnownAllergies {
        user_id: String,
        recorded_at: String,
    },
    HasAllergies {
        active: i64,
    },
}

pub fn record_allergy(
    db: &Db,
    request: &CommandRequest,
    action: &AllergyAction,
) -> Result<String, CommandError> {
    match action {
        AllergyAction::Entry(entry) => record_entry(db, HistoryKind::Allergy, request, entry),
        AllergyAction::NoKnownAllergies { chart_id } => {
            let patient_id = patient_of_chart(db, chart_id)?;
            commands::run_refusable(
                db,
                RECORD_ALLERGY,
                request,
                RECORD_CHART,
                patient_id.as_deref(),
                |db, command_id| write_no_known_allergies(db, request, chart_id, command_id),
            )
        }
    }
}

pub fn record_medication(
    db: &Db,
    request: &CommandRequest,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    record_entry(db, HistoryKind::Medication, request, action)
}

pub fn record_problem(
    db: &Db,
    request: &CommandRequest,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    record_entry(db, HistoryKind::Problem, request, action)
}

pub fn record_risk_flag(
    db: &Db,
    request: &CommandRequest,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    record_entry(db, HistoryKind::RiskFlag, request, action)
}

pub fn record_vital_sign(
    db: &Db,
    request: &CommandRequest,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    record_entry(db, HistoryKind::VitalSign, request, action)
}

pub fn premed_taken(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        PREMED_TAKEN,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_premed_taken(db, request, chart_id, command_id),
    )
}

pub fn review_history(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    details: &ReviewDetails,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        REVIEW_HISTORY,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_review(db, request, chart_id, details, command_id),
    )
}

pub fn acknowledge_history(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    details: &HistoryAcknowledgmentDetails,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        ACKNOWLEDGE_HISTORY,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_acknowledgment(db, request, chart_id, details, command_id),
    )
}

pub fn entry_chart(db: &Db, kind: HistoryKind, id: &str) -> rusqlite::Result<Option<String>> {
    Ok(load_entry(db, kind, id)?.map(|entry| entry.chart_id))
}

pub fn allergy_status(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<AllergyStatus, CommandError> {
    commands::read(
        db,
        reader,
        ALLERGY_STATUS,
        VIEW_CHART_SUMMARY,
        ReadTarget::Chart(chart_id),
        |db| current_allergy_status(db, chart_id),
    )
}

pub(crate) fn current_allergy_status(db: &Db, chart_id: &str) -> rusqlite::Result<AllergyStatus> {
    let active = history_on_chart(db, HistoryKind::Allergy, chart_id)?
        .iter()
        .filter(|listed| listed.entry.is_active())
        .count() as i64;
    if active > 0 {
        return Ok(AllergyStatus::HasAllergies { active });
    }
    let review = chart_events::latest_review_listing_negative(db, chart_id, ALLERGY_LIST)?;
    Ok(
        review.map_or(AllergyStatus::UnknownHistory, |(user_id, recorded_at)| {
            AllergyStatus::NoKnownAllergies {
                user_id,
                recorded_at,
            }
        }),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartHeader {
    pub patient_id: String,
    pub patient_name: String,
    pub birth_date: Option<String>,
    pub chart_number: Option<String>,
    pub medical_alerts: Vec<String>,
}

pub fn chart_header(db: &Db, reader: &Reader, chart_id: &str) -> Result<ChartHeader, CommandError> {
    commands::read(
        db,
        reader,
        CHART_HEADER,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| current_chart_header(db, chart_id),
    )
}

fn current_chart_header(db: &Db, chart_id: &str) -> Result<ChartHeader, ClinicalError> {
    let (patient_id, patient_name, birth_date) = db
        .conn()
        .query_row(
            "SELECT patient.id, person.first_name || ' ' || person.last_name, person.birth_date \
             FROM chart \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE chart.id = ?1",
            [chart_id],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    let chart_number = patients::first_chart_number(db, &patient_id)?;
    let medical_alerts = history_on_chart(db, HistoryKind::Allergy, chart_id)?
        .into_iter()
        .filter(|listed| listed.entry.is_active())
        .map(|listed| listed.entry.name)
        .collect();
    Ok(ChartHeader {
        patient_id,
        patient_name,
        birth_date,
        chart_number,
        medical_alerts,
    })
}

pub fn chart_history(
    db: &Db,
    reader: &Reader,
    kind: HistoryKind,
    chart_id: &str,
) -> Result<Vec<ChartHistoryEntry>, CommandError> {
    commands::read(
        db,
        reader,
        CHART_HISTORY,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| history_on_chart(db, kind, chart_id),
    )
}

pub fn medical_history(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<MedicalHistory, CommandError> {
    commands::read(
        db,
        reader,
        MEDICAL_HISTORY,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| current_medical_history(db, chart_id),
    )
}

fn current_medical_history(db: &Db, chart_id: &str) -> Result<MedicalHistory, ClinicalError> {
    patient_of_chart(db, chart_id)?.ok_or(ClinicalError::UnknownChart)?;
    let office_id = chart_office_id(db, chart_id)?.ok_or(ClinicalError::UnknownChart)?;
    Ok(MedicalHistory {
        allergy_status: current_allergy_status(db, chart_id)?,
        last_review: chart_events::latest_history_review(db, chart_id)?.map(|review| LastReview {
            user_name: review.user_name,
            recorded_at: review.recorded_at,
            lists: review.lists,
            patient_confirmed: review.patient_confirmed,
            at_visit: review
                .appointment_id
                .as_deref()
                .is_some_and(|appointment_id| !appointment_id.is_empty()),
        }),
        allergies: history_records(db, HistoryKind::Allergy, chart_id)?,
        medications: history_records(db, HistoryKind::Medication, chart_id)?,
        risk_flags: history_records(db, HistoryKind::RiskFlag, chart_id)?,
        vitals: history_records(db, HistoryKind::VitalSign, chart_id)?,
        premed_taken_today: premed_taken_today(db, chart_id, &office_id)?,
        acknowledgments: acknowledgments_on_chart(db, chart_id)?,
    })
}

pub(crate) fn acknowledgments_on_chart(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<Vec<MedicalHistoryAcknowledgment>> {
    let mut statement = db.conn().prepare(
        "SELECT ack.id, ack.chart_id, ack.patient_id, ack.signer_name, ack.signer_person_id, \
                ack.signed_on, ack.acknowledged_at, ack.recorded_by_user_id, user.name, \
                ack.appointment_id, ack.note \
         FROM medical_history_acknowledgment ack \
         JOIN user ON user.id = ack.recorded_by_user_id \
         WHERE ack.chart_id = ?1 \
         ORDER BY ack.position DESC",
    )?;
    statement
        .query_map([chart_id], |row| {
            let signed_on: SqlDate = row.get(5)?;
            let acknowledged_at: SqlInstant = row.get(6)?;
            let appointment_id: Option<String> = row.get(9)?;
            Ok(MedicalHistoryAcknowledgment {
                id: row.get(0)?,
                chart_id: row.get(1)?,
                patient_id: row.get(2)?,
                signer_name: row.get(3)?,
                signer_person_id: row.get(4)?,
                signed_on: signed_on.0,
                acknowledged_at: instant_text(acknowledged_at.0),
                recorded_by_user_id: row.get(7)?,
                recorded_by_name: row.get(8)?,
                at_visit: appointment_id.is_some(),
                note: row.get(10)?,
            })
        })?
        .collect()
}

fn chart_office_id(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient.home_office_id FROM chart \
             JOIN patient ON patient.id = chart.patient_id WHERE chart.id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()
}

fn active_premed_flag(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM risk_flag WHERE chart_id = ?1 AND flag = ?2 AND status = ?3",
            params![chart_id, PREMEDICATION_FLAG, ACTIVE_STATUS],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn has_active_risk_flag(db: &Db, chart_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM risk_flag \
         WHERE chart_id = ?1 AND status = ?2 AND flag NOT IN (?3, ?4))",
        params![chart_id, ACTIVE_STATUS, TOBACCO_FLAG, DIABETES_FLAG],
        |row| row.get(0),
    )
}

fn premed_taken_today(
    db: &Db,
    chart_id: &str,
    office_id: &str,
) -> rusqlite::Result<Option<PremedTaken>> {
    let Some(flag_id) = active_premed_flag(db, chart_id)? else {
        return Ok(None);
    };
    let latest =
        chart_events::latest_event_of_type(db, StreamType::RiskFlag, &flag_id, TAKEN_EVENT)?;
    let today = local_time::local_today(db, office_id)?;
    match latest {
        Some((user_name, recorded_at))
            if local_time::local_date_at(db, office_id, recorded_at.0)? == today =>
        {
            Ok(Some(PremedTaken {
                user_name,
                recorded_at: instant_text(recorded_at.0),
            }))
        }
        _ => Ok(None),
    }
}

fn history_records(
    db: &Db,
    kind: HistoryKind,
    chart_id: &str,
) -> rusqlite::Result<Vec<HistoryRecord>> {
    history_on_chart(db, kind, chart_id)?
        .into_iter()
        .map(|listed| {
            let superseded =
                chart_events::history::superseded_versions(db, kind, &listed.entry.id)?;
            let allowed_actions = entry_actions(kind, &listed)?;
            Ok(HistoryRecord {
                listed,
                superseded,
                allowed_actions,
            })
        })
        .collect()
}

fn entry_actions(
    kind: HistoryKind,
    listed: &ChartHistoryEntry,
) -> rusqlite::Result<Vec<EntryAction>> {
    if matches!(listed.provenance, Provenance::Unreviewed(_)) {
        return Ok(Vec::new());
    }
    Ok(allowed_actions(
        read_state(&listed.entry.status)?,
        HistoryCtx { kind },
    ))
}

fn history_on_chart(
    db: &Db,
    kind: HistoryKind,
    chart_id: &str,
) -> rusqlite::Result<Vec<ChartHistoryEntry>> {
    let Some(office_id) = chart_office_id(db, chart_id)? else {
        return Ok(Vec::new());
    };
    let mut listed = entries_on_chart(db, kind, chart_id, &office_id)?;
    for imported in unreviewed_candidates(db, kind, chart_id, &office_id)? {
        let copy = chart_events::copy_of(
            db,
            chart_id,
            kind.stream_type().as_str(),
            &imported.entry.id,
        )?;
        if copy.is_none() {
            listed.push(imported);
        }
    }
    Ok(listed)
}

pub fn stored_entry(
    db: &Db,
    reader: &Reader,
    kind: HistoryKind,
    id: &str,
) -> Result<Option<EntryProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_ENTRY,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: kind.table(),
            id,
        },
        |db| load_entry(db, kind, id),
    )
}

pub(crate) fn load_entry(
    db: &Db,
    kind: HistoryKind,
    id: &str,
) -> rusqlite::Result<Option<EntryProjection>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT id, chart_id, {name}, {detail}, {source}, status, last_event_id \
                 FROM {table} WHERE id = ?1",
                name = kind.name_column(),
                detail = kind.detail_column(),
                source = kind.source_column(false),
                table = kind.table(),
            ),
            [id],
            entry_projection,
        )
        .optional()
}

fn entry_projection(row: &rusqlite::Row) -> rusqlite::Result<EntryProjection> {
    Ok(EntryProjection {
        id: row.get(0)?,
        chart_id: row.get(1)?,
        name: row.get(2)?,
        detail: row.get(3)?,
        source: row.get(4)?,
        status: row.get(5)?,
        last_event_id: row.get(6)?,
    })
}

fn entries_on_chart(
    db: &Db,
    kind: HistoryKind,
    chart_id: &str,
    office_id: &str,
) -> rusqlite::Result<Vec<ChartHistoryEntry>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT entry.id, entry.chart_id, entry.{name}, entry.{detail}, {entry_source}, entry.status, \
                entry.last_event_id, source.id, source_chart.id, source_chart.name, \
                created.recorded_at, author.name \
         FROM {table} entry \
         {created} \
         JOIN user author ON author.id = created.user_id \
         {source} \
         WHERE entry.chart_id = ?1 ORDER BY created.position",
        name = kind.name_column(),
        detail = kind.detail_column(),
        entry_source = kind.source_column(true),
        table = kind.table(),
        created = chart_events::creating_event_join("created", kind.stream_type(), "entry.id"),
        source = chart_events::copied_source_join("created"),
    ))?;
    statement
        .query_map(params![chart_id], |row| {
            let source = chart_events::imported_source(row.get(7)?, row.get(8)?, row.get(9)?);
            let recorded_at: SqlInstant = row.get(10)?;
            Ok(ChartHistoryEntry {
                entry: entry_projection(row)?,
                provenance: source.map_or(Provenance::Recorded, Provenance::CopiedFromImport),
                recorded_at: instant_text(recorded_at.0),
                recorded_on: local_time::local_date_at(db, office_id, recorded_at.0)?,
                recorded_by: row.get(11)?,
            })
        })?
        .collect()
}

fn unreviewed_candidates(
    db: &Db,
    kind: HistoryKind,
    office_chart_id: &str,
    office_id: &str,
) -> rusqlite::Result<Vec<ChartHistoryEntry>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT entry.id, entry.chart_id, entry.{name}, entry.{detail}, {entry_source}, entry.status, \
                entry.last_event_id, imported.name, created.recorded_at, author.name \
         FROM {table} entry \
         {created} \
         JOIN user author ON author.id = created.user_id \
         JOIN chart imported ON imported.id = entry.chart_id \
         JOIN chart office ON office.patient_id = imported.patient_id \
         WHERE office.id = ?1 AND office.role = ?2 \
           AND imported.role = ?3 AND imported.record_state = ?4 AND entry.status = ?5 \
         ORDER BY created.position",
        name = kind.name_column(),
        detail = kind.detail_column(),
        entry_source = kind.source_column(true),
        table = kind.table(),
        created = chart_events::creating_event_join("created", kind.stream_type(), "entry.id"),
    ))?;
    statement
        .query_map(
            params![
                office_chart_id,
                OFFICE_CHART_ROLE,
                IMPORTED_CHART_ROLE,
                ACTIVE_RECORD_STATE,
                ACTIVE_STATUS
            ],
            |row| {
                let entry = entry_projection(row)?;
                let source = chart_events::ImportedSource {
                    chart_id: entry.chart_id.clone(),
                    chart_name: row.get(7)?,
                    event_id: entry.last_event_id.clone(),
                };
                let recorded_at: SqlInstant = row.get(8)?;
                Ok(ChartHistoryEntry {
                    entry,
                    provenance: Provenance::Unreviewed(source),
                    recorded_at: instant_text(recorded_at.0),
                    recorded_on: local_time::local_date_at(db, office_id, recorded_at.0)?,
                    recorded_by: row.get(9)?,
                })
            },
        )?
        .collect()
}

pub fn replay_entry(
    db: &Db,
    reader: &Reader,
    kind: HistoryKind,
    id: &str,
) -> Result<Option<EntryProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_ENTRY,
        VIEW_CHART,
        ReadTarget::ChartRow {
            table: kind.table(),
            id,
        },
        |db| chart_events::history::replay(db, kind, id),
    )
}

fn record_entry(
    db: &Db,
    kind: HistoryKind,
    request: &CommandRequest,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    let chart_id = chart_of_action(db, kind, action)?;
    let patient_id = match &chart_id {
        Some(chart_id) => patient_of_chart(db, chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        kind.operation(),
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_entry(db, kind, request, action, command_id),
    )
}

fn chart_of_action(
    db: &Db,
    kind: HistoryKind,
    action: &HistoryAction,
) -> rusqlite::Result<Option<String>> {
    match action {
        HistoryAction::Record { chart_id, .. } => Ok(Some(chart_id.to_string())),
        HistoryAction::Revise { id, .. }
        | HistoryAction::EnteredInError { id, .. }
        | HistoryAction::Inactivated { id, .. } => {
            Ok(load_entry(db, kind, id)?.map(|entry| entry.chart_id))
        }
    }
}

fn write_entry(
    db: &Db,
    kind: HistoryKind,
    request: &CommandRequest,
    action: &HistoryAction,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let recorded_at = db.now_utc();
    match action {
        HistoryAction::Record { chart_id, details } => {
            let owner = writable_chart(db, chart_id)?;
            validate_details(db, kind, chart_id, None, details)?;
            let id = start_entry(
                db,
                kind,
                command_id,
                &EntryStart {
                    chart_id,
                    event_type: RECORDED_EVENT,
                    details: *details,
                    source_event_id: None,
                },
            )?;
            audit(db, kind, request, &id, &owner.patient_id, command_id)?;
            Ok(id)
        }
        HistoryAction::Revise {
            id,
            details,
            reason,
        } => {
            let entry = correctable_entry(db, kind, id, reason, HistoryEvent::Revised)?;
            let owner = writable_chart(db, &entry.chart_id)?;
            validate_details(db, kind, &entry.chart_id, Some(id), details)?;
            let payload = details_payload(db, kind, details, Some((REASON_FIELD, reason)))?;
            append(
                db,
                kind,
                command_id,
                recorded_at,
                &StreamEvent {
                    chart_id: &entry.chart_id,
                    stream_id: id,
                    event_type: REVISED_EVENT,
                    payload: &payload,
                },
            )?;
            audit(db, kind, request, id, &owner.patient_id, command_id)?;
            Ok(id.to_string())
        }
        HistoryAction::EnteredInError { id, reason } => {
            let entry = correctable_entry(db, kind, id, reason, HistoryEvent::EnteredInError)?;
            let owner = writable_chart(db, &entry.chart_id)?;
            let payload = reason_payload(db, reason)?;
            append(
                db,
                kind,
                command_id,
                recorded_at,
                &StreamEvent {
                    chart_id: &entry.chart_id,
                    stream_id: id,
                    event_type: ENTERED_IN_ERROR_EVENT,
                    payload: &payload,
                },
            )?;
            audit(db, kind, request, id, &owner.patient_id, command_id)?;
            Ok(id.to_string())
        }
        HistoryAction::Inactivated { id, reason } => {
            let entry = correctable_entry(db, kind, id, reason, HistoryEvent::Inactivated)?;
            let owner = writable_chart(db, &entry.chart_id)?;
            let payload = reason_payload(db, reason)?;
            append(
                db,
                kind,
                command_id,
                recorded_at,
                &StreamEvent {
                    chart_id: &entry.chart_id,
                    stream_id: id,
                    event_type: INACTIVATED_EVENT,
                    payload: &payload,
                },
            )?;
            audit(db, kind, request, id, &owner.patient_id, command_id)?;
            Ok(id.to_string())
        }
    }
}

fn validate_details(
    db: &Db,
    kind: HistoryKind,
    chart_id: &str,
    own_id: Option<&str>,
    details: &EntryDetails,
) -> Result<(), ClinicalError> {
    match kind {
        HistoryKind::RiskFlag => validate_risk_flag(db, chart_id, own_id, details),
        HistoryKind::VitalSign => validate_vitals(details),
        HistoryKind::Allergy | HistoryKind::Medication | HistoryKind::Problem => Ok(()),
    }
}

fn whole_number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn validate_vitals(details: &EntryDetails) -> Result<(), ClinicalError> {
    let pressure = details
        .name
        .split_once('/')
        .and_then(|(systolic, diastolic)| {
            Some((whole_number(systolic)?, whole_number(diastolic)?))
        });
    match pressure {
        Some((systolic, diastolic))
            if SYSTOLIC_RANGE.contains(&systolic) && DIASTOLIC_RANGE.contains(&diastolic) =>
        {
            if diastolic >= systolic {
                return Err(ClinicalError::DiastolicNotBelowSystolic);
            }
        }
        _ => return Err(ClinicalError::InvalidBloodPressure),
    }
    match details.detail {
        Some(pulse) if !whole_number(pulse).is_some_and(|rate| PULSE_RANGE.contains(&rate)) => {
            Err(ClinicalError::InvalidPulse)
        }
        _ => Ok(()),
    }
}

fn valid_diabetes_detail(detail: &str) -> bool {
    if detail == DIABETES_NONE || detail == HBA1C_UNKNOWN {
        return true;
    }
    let (whole, tenths) = detail
        .split_once('.')
        .map_or((detail, None), |(whole, tenths)| (whole, Some(tenths)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    !whole.is_empty()
        && digits(whole)
        && tenths.is_none_or(|tenths| tenths.len() == 1 && digits(tenths))
        && detail
            .parse::<f64>()
            .is_ok_and(|percent| HBA1C_RANGE.contains(&percent))
}

fn validate_risk_flag(
    db: &Db,
    chart_id: &str,
    own_id: Option<&str>,
    details: &EntryDetails,
) -> Result<(), ClinicalError> {
    let flag = details.name;
    if !RISK_FLAGS.contains(&flag) {
        return Err(ClinicalError::UnknownRiskFlag);
    }
    if flag == ASA_FLAG
        && !details
            .detail
            .is_some_and(|class| ASA_CLASSES.contains(&class))
    {
        return Err(ClinicalError::InvalidAsaClass);
    }
    if flag == TOBACCO_FLAG
        && !details
            .detail
            .is_some_and(|level| TOBACCO_LEVELS.contains(&level))
    {
        return Err(ClinicalError::InvalidTobaccoDetail);
    }
    if flag == DIABETES_FLAG && !details.detail.is_some_and(valid_diabetes_detail) {
        return Err(ClinicalError::InvalidHba1c);
    }
    if flag == PREMEDICATION_FLAG
        && !details
            .detail
            .is_some_and(|regimen| !regimen.trim().is_empty())
    {
        return Err(ClinicalError::PremedRegimenRequired);
    }
    let already_active: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM risk_flag \
         WHERE chart_id = ?1 AND flag = ?2 AND status = ?3 AND id IS NOT ?4)",
        params![chart_id, flag, ACTIVE_STATUS, own_id],
        |row| row.get(0),
    )?;
    if already_active {
        Err(ClinicalError::RiskFlagAlreadyActive)
    } else {
        Ok(())
    }
}

fn write_premed_taken(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let flag_id = active_premed_flag(db, chart_id)?.ok_or(ClinicalError::NoActivePremedFlag)?;
    append(
        db,
        HistoryKind::RiskFlag,
        command_id,
        db.now_utc(),
        &StreamEvent {
            chart_id,
            stream_id: &flag_id,
            event_type: TAKEN_EVENT,
            payload: EMPTY_PAYLOAD,
        },
    )?;
    commands::audit_success(
        db,
        request,
        PREMED_TAKEN,
        HistoryKind::RiskFlag.table(),
        &flag_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(flag_id)
}

pub(crate) fn start_entry(
    db: &Db,
    kind: HistoryKind,
    command_id: &Command,
    start: &EntryStart,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    let source_field = start
        .source_event_id
        .map(|source_event_id| (SOURCE_EVENT_FIELD, source_event_id));
    let payload = details_payload(db, kind, &start.details, source_field)?;
    append(
        db,
        kind,
        command_id,
        db.now_utc(),
        &StreamEvent {
            chart_id: start.chart_id,
            stream_id: &id,
            event_type: start.event_type,
            payload: &payload,
        },
    )?;
    Ok(id)
}

fn write_no_known_allergies(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let recorded_at = db.now_utc();
    let owner = writable_chart(db, chart_id)?;
    if matches!(
        current_allergy_status(db, chart_id)?,
        AllergyStatus::HasAllergies { .. }
    ) {
        return Err(ClinicalError::ActiveAllergiesOnChart);
    }
    let payload: String = db.conn().query_row(
        "SELECT json_object('reviewed', json_array(?1), 'reviewed_negative', json_array(?1))",
        [ALLERGY_LIST],
        |row| row.get(0),
    )?;
    write_review_event(
        db,
        request,
        &ReviewWrite {
            operation: RECORD_ALLERGY,
            chart_id,
            patient_id: &owner.patient_id,
            payload: &payload,
        },
        command_id,
        recorded_at,
    )
}

fn write_review(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    details: &ReviewDetails,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let recorded_at = db.now_utc();
    let owner = writable_chart(db, chart_id)?;
    if details.lists.is_empty() {
        return Err(ClinicalError::NothingToReview);
    }
    if let Some(appointment_id) = details.appointment_id {
        require_appointment_on_chart(db, appointment_id, chart_id)?;
    }
    let reviewed = details
        .lists
        .iter()
        .map(|kind| format!("\"{}\"", kind.table()))
        .collect::<Vec<_>>()
        .join(",");
    let confirmed = if details.patient_confirmed {
        "true"
    } else {
        "false"
    };
    let payload: String = db.conn().query_row(
        "SELECT json_object('reviewed', json(?1), 'reviewed_negative', json_array(), \
                            'patient_confirmed', json(?2), 'appointment_id', ?3)",
        params![format!("[{reviewed}]"), confirmed, details.appointment_id],
        |row| row.get(0),
    )?;
    write_review_event(
        db,
        request,
        &ReviewWrite {
            operation: REVIEW_HISTORY,
            chart_id,
            patient_id: &owner.patient_id,
            payload: &payload,
        },
        command_id,
        recorded_at,
    )
}

struct ReviewWrite<'a> {
    operation: &'a str,
    chart_id: &'a str,
    patient_id: &'a str,
    payload: &'a str,
}

fn write_review_event(
    db: &Db,
    request: &CommandRequest,
    review: &ReviewWrite,
    command_id: &Command,
    recorded_at: NaiveDateTime,
) -> Result<String, ClinicalError> {
    let event_id = chart_events::append_event(
        db,
        command_id,
        recorded_at,
        &NewEvent {
            chart_id: review.chart_id,
            stream_type: StreamType::HistoryReview,
            stream_id: review.chart_id,
            event_type: REVIEWED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: review.payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        review.operation,
        chart_events::EVENT_TABLE,
        &event_id,
        Some(review.patient_id),
        command_id,
    )?;
    Ok(event_id)
}

fn correctable_entry(
    db: &Db,
    kind: HistoryKind,
    id: &str,
    reason: &str,
    event: HistoryEvent,
) -> Result<EntryProjection, ClinicalError> {
    if reason.trim().is_empty() {
        return Err(ClinicalError::ReasonRequired);
    }
    let entry = load_entry(db, kind, id)?.ok_or(ClinicalError::UnknownHistoryEntry)?;
    transition(Some(read_state(&entry.status)?), event, HistoryCtx { kind })?;
    Ok(entry)
}

fn append(
    db: &Db,
    kind: HistoryKind,
    command_id: &Command,
    recorded_at: NaiveDateTime,
    event: &StreamEvent,
) -> rusqlite::Result<String> {
    chart_events::append_event(
        db,
        command_id,
        recorded_at,
        &NewEvent {
            chart_id: event.chart_id,
            stream_type: kind.stream_type(),
            stream_id: event.stream_id,
            event_type: event.event_type,
            schema_version: SCHEMA_VERSION,
            payload: event.payload,
        },
    )
}

fn audit(
    db: &Db,
    kind: HistoryKind,
    request: &CommandRequest,
    id: &str,
    patient_id: &str,
    command_id: &str,
) -> rusqlite::Result<()> {
    commands::audit_success(
        db,
        request,
        kind.operation(),
        kind.table(),
        id,
        Some(patient_id),
        command_id,
    )
}

fn normalized_source(kind: HistoryKind, source: Option<&str>) -> Option<&str> {
    if kind != HistoryKind::Medication {
        return None;
    }
    source.map(str::trim).filter(|value| !value.is_empty())
}

fn details_payload(
    db: &Db,
    kind: HistoryKind,
    details: &EntryDetails,
    extra: Option<(&str, &str)>,
) -> rusqlite::Result<String> {
    let source = normalized_source(kind, details.source);
    let (field, value) = extra.unzip();
    db.conn().query_row(
        &format!(
            "WITH details(json) AS (SELECT json_object('{name}', :name, '{detail}', :detail)), \
                  sourced(json) AS (SELECT CASE WHEN :source IS NULL THEN json \
                                                ELSE json_set(json, '$.source', :source) END FROM details) \
             SELECT CASE WHEN :field IS NULL THEN json \
                         ELSE json_set(json, '$.' || :field, :value) END \
             FROM sourced",
            name = kind.name_column(),
            detail = kind.detail_column(),
        ),
        rusqlite::named_params! {
            ":name": details.name,
            ":detail": details.detail,
            ":source": source,
            ":field": field,
            ":value": value,
        },
        |row| row.get(0),
    )
}

fn write_acknowledgment(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    details: &HistoryAcknowledgmentDetails,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let office_id = chart_office_id(db, chart_id)?.ok_or(ClinicalError::UnknownChart)?;
    let signer_name = details.signer_name.trim();
    if signer_name.is_empty() {
        return Err(ClinicalError::AcknowledgmentSignerRequired);
    }
    if let Some(person_id) = details.signer_person_id {
        let known: Option<i64> = db
            .conn()
            .query_row("SELECT 1 FROM person WHERE id = ?1", [person_id], |row| {
                row.get(0)
            })
            .optional()?;
        if known.is_none() {
            return Err(ClinicalError::UnknownAcknowledgmentSigner);
        }
    }
    let today = local_time::local_today(db, &office_id)?;
    let signed_on = details.signed_on.unwrap_or(today);
    if signed_on > today {
        return Err(ClinicalError::AcknowledgmentDateInFuture);
    }
    if let Some(appointment_id) = details.appointment_id {
        require_appointment_on_chart(db, appointment_id, chart_id)?;
    }
    let note = details
        .note
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let ack_id = new_ulid(db)?;
    let acknowledged_at = db.now_utc();
    db.conn().execute(
        "INSERT INTO medical_history_acknowledgment \
         (id, position, chart_id, patient_id, signer_name, signer_person_id, signed_on, \
          acknowledged_at, recorded_by_user_id, appointment_id, note, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM medical_history_acknowledgment), \
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            ack_id,
            chart_id,
            owner.patient_id,
            signer_name,
            details.signer_person_id,
            SqlDate(signed_on),
            SqlInstant(acknowledged_at),
            request.user_id,
            details.appointment_id,
            note,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        ACKNOWLEDGE_HISTORY,
        ACKNOWLEDGMENT_TABLE,
        &ack_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(ack_id)
}

fn reason_payload(db: &Db, reason: &str) -> rusqlite::Result<String> {
    db.conn()
        .query_row("SELECT json_object('reason', ?1)", [reason], |row| {
            row.get(0)
        })
}
