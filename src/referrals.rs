use std::collections::BTreeSet;

use chrono::NaiveDate;
pub use prakari_rules::referral_lifecycle::{
    COMPLETED_STATUS, LOST_STATUS, ReferralAction, ReferralEvent, ReferralRefusal, ReferralState,
    SCHEDULED_STATUS, SENT_STATUS, allowed_actions, transition,
};
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::chart_summary;
use crate::clinical::{
    self, AnatomicalTargetInput, ClinicalError, RecordedFinding, patient_of_chart, writable_chart,
};
use crate::commands::{
    self, Change, Command, CommandError, CommandRequest, PatientSight, ReadTarget, Reader,
};
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::documents::REGISTERED_STATUS;
use crate::finding_types::{FindingType, MissingReason};
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};
use crate::plans;
use crate::referral_sources;
use crate::registration;

const LIST_REFERRAL_PROVIDERS: &str = "list_referral_providers";
const SET_REFERRAL_PROVIDER: &str = "set_referral_provider";
const LIST_OUTGOING_REFERRALS: &str = "list_outgoing_referrals";
const CREATE_OUTGOING_REFERRAL: &str = "create_outgoing_referral";
const UPDATE_OUTGOING_REFERRAL_STATUS: &str = "update_outgoing_referral_status";
const FILE_SPECIALIST_REPORT: &str = "file_specialist_report";
const LIST_INCOMING_REFERRALS: &str = "list_incoming_referrals";
const RECORD_INCOMING_REFERRAL: &str = "record_incoming_referral";
const SEND_CONSULT_REPORT: &str = "send_consult_report";

const REFERRAL_PROVIDER_TABLE: &str = "referral_provider";
const OUTGOING_REFERRAL_TABLE: &str = "outgoing_referral";
const INCOMING_REFERRAL_TABLE: &str = "incoming_referral";
const PATIENT_TABLE: &str = "patient";
const UNIVERSAL_NUMBERING: &str = "universal";

const CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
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
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const EDIT_PATIENT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const WRITE_NOTES: Access = Access {
    permission: Permission::NoteWrite,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferralDirection {
    Outgoing,
    Incoming,
    Both,
}

impl ReferralDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
            Self::Both => "both",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "outgoing" => Some(Self::Outgoing),
            "incoming" => Some(Self::Incoming),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub fn allows_outgoing(self) -> bool {
        matches!(self, Self::Outgoing | Self::Both)
    }

    pub fn allows_incoming(self) -> bool {
        matches!(self, Self::Incoming | Self::Both)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferralUrgency {
    Routine,
    Soon,
    Urgent,
}

impl ReferralUrgency {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Routine => "routine",
            Self::Soon => "soon",
            Self::Urgent => "urgent",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "routine" => Some(Self::Routine),
            "soon" => Some(Self::Soon),
            "urgent" => Some(Self::Urgent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralProvider {
    pub id: String,
    pub name: String,
    pub specialty: String,
    pub practice_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub direction: ReferralDirection,
    pub referral_source_id: Option<String>,
    pub retired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReferralProviderInput<'a> {
    pub id: Option<&'a str>,
    pub name: &'a str,
    pub specialty: &'a str,
    pub practice_name: Option<&'a str>,
    pub phone: Option<&'a str>,
    pub email: Option<&'a str>,
    pub direction: ReferralDirection,
    pub retired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralProviderSet {
    pub id: String,
    pub referral_source_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewOutgoingReferral<'a> {
    pub chart_id: &'a str,
    pub recipient_provider_id: &'a str,
    pub referring_provider_id: &'a str,
    pub plan_item_id: Option<&'a str>,
    pub tooth: Option<&'a str>,
    pub reason: &'a str,
    pub urgency: ReferralUrgency,
    pub sent_on: Option<NaiveDate>,
    pub document_ids: &'a [&'a str],
    pub note_id: Option<&'a str>,
    pub coverage_id: Option<&'a str>,
    pub attach_active_coverage: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutgoingReferralStatusUpdate<'a> {
    pub referral_id: &'a str,
    pub status: ReferralState,
    pub scheduled_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecialistReport<'a> {
    pub referral_id: &'a str,
    pub completed_on: NaiveDate,
    pub report_summary: &'a str,
    pub report_document_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewIncomingReferral<'a> {
    pub patient_id: &'a str,
    pub referring_provider_id: &'a str,
    pub reason: Option<&'a str>,
    pub received_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingReferralRecorded {
    pub id: String,
    pub referral_source_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsultReport<'a> {
    pub incoming_referral_id: &'a str,
    pub summary: &'a str,
    pub sent_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralDocumentSummary {
    pub document_id: String,
    pub kind: String,
    pub relative_path: String,
    pub teeth: Vec<String>,
    pub acquired_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingReferralView {
    pub id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub office_id: String,
    pub recipient_provider_id: String,
    pub recipient_name: String,
    pub recipient_specialty: String,
    pub recipient_practice_name: Option<String>,
    pub referring_provider_id: String,
    pub referring_provider_name: String,
    pub plan_item_id: Option<String>,
    pub plan_item_text: Option<String>,
    pub tooth: Option<String>,
    pub reason: String,
    pub urgency: ReferralUrgency,
    pub status: ReferralState,
    pub sent_on: NaiveDate,
    pub scheduled_on: Option<NaiveDate>,
    pub completed_on: Option<NaiveDate>,
    pub note_id: Option<String>,
    pub coverage_id: Option<String>,
    pub insurance_summary: Option<String>,
    pub perio_diagnosis_summary: Option<String>,
    pub documents: Vec<ReferralDocumentSummary>,
    pub report_document_id: Option<String>,
    pub report_summary: Option<String>,
    pub allowed_actions: Vec<ReferralAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingReferralView {
    pub id: String,
    pub patient_id: String,
    pub office_id: String,
    pub referring_provider_id: String,
    pub referring_provider_name: String,
    pub referring_provider_specialty: String,
    pub referring_provider_practice_name: Option<String>,
    pub referral_source_id: String,
    pub referral_source_name: String,
    pub reason: Option<String>,
    pub received_on: NaiveDate,
    pub consult_report_sent_on: Option<NaiveDate>,
    pub consult_report_summary: Option<String>,
    pub consult_report_sent_by_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpecialistCompletion {
    pub(crate) completed_on: NaiveDate,
    pub(crate) recipient_name: String,
}

#[derive(Debug)]
pub enum ReferralError {
    ProviderNameRequired,
    ProviderSpecialtyRequired,
    ProviderNameTaken,
    UnknownProvider,
    ProviderRetired,
    ProviderWrongDirection,
    UnknownChart,
    UnknownPatient,
    UnknownReferringDentist,
    UnknownPlanItem,
    PlanItemAlreadyCompleted,
    UnknownDocument,
    UnknownNote,
    UnknownCoverage,
    ReasonRequired,
    ReportSummaryRequired,
    ConsultSummaryRequired,
    UnknownReferral,
    UnknownIncomingReferral,
    InvalidStatusTransition(ReferralRefusal),
    StatusNotUpdatable,
    DateBeforeSent,
    DateBeforeReceived,
    ConsultReportAlreadySent,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ReferralError {
    fn from(failure: rusqlite::Error) -> Self {
        ReferralError::Database(failure)
    }
}

impl From<ZoneError> for ReferralError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => ReferralError::Database(failure),
            other => ReferralError::Zone(other),
        }
    }
}

impl From<ReferralError> for CommandError {
    fn from(failure: ReferralError) -> Self {
        match failure {
            ReferralError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Referral(other),
        }
    }
}

fn trim_optional(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|value| !value.is_empty())
}

pub fn list_referral_providers(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<ReferralProvider>, CommandError> {
    let allowed = [CATALOG, VIEW_CHART, WRITE_PLANS, VIEW_PATIENT];
    let mut permitted = false;
    for access in allowed {
        if commands::read_permitted(db, reader, access, ReadTarget::Query)? {
            permitted = true;
            break;
        }
    }
    if !permitted {
        commands::authorize_read(
            db,
            reader,
            LIST_REFERRAL_PROVIDERS,
            CATALOG,
            ReadTarget::Query,
        )?;
    }
    let mut statement = db.conn().prepare(
        "SELECT id, name, specialty, practice_name, phone, email, direction, \
                referral_source_id, retired \
         FROM referral_provider \
         ORDER BY retired, name, id",
    )?;
    let providers = statement
        .query_map([], |row| {
            let direction_raw: String = row.get(6)?;
            let direction =
                ReferralDirection::parse(&direction_raw).ok_or(rusqlite::Error::InvalidQuery)?;
            Ok(ReferralProvider {
                id: row.get(0)?,
                name: row.get(1)?,
                specialty: row.get(2)?,
                practice_name: row.get(3)?,
                phone: row.get(4)?,
                email: row.get(5)?,
                direction,
                referral_source_id: row.get(7)?,
                retired: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(providers)
}

pub fn set_referral_provider(
    db: &Db,
    request: &CommandRequest,
    input: &ReferralProviderInput,
) -> Result<ReferralProviderSet, CommandError> {
    let id = commands::run_refusable(
        db,
        SET_REFERRAL_PROVIDER,
        request,
        CATALOG,
        None,
        |db, command_id| write_provider(db, request, input, command_id),
    )?;
    let referral_source_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT referral_source_id FROM referral_provider WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(ReferralProviderSet {
        id,
        referral_source_id,
    })
}

fn provider_source_name(name: &str, specialty: &str) -> String {
    format!("{name} ({specialty})")
}

fn write_provider(
    db: &Db,
    request: &CommandRequest,
    input: &ReferralProviderInput,
    command_id: &str,
) -> Result<String, ReferralError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ReferralError::ProviderNameRequired);
    }
    let specialty = input.specialty.trim();
    if specialty.is_empty() {
        return Err(ReferralError::ProviderSpecialtyRequired);
    }
    let practice_name = trim_optional(input.practice_name);
    let phone = trim_optional(input.phone);
    let email = trim_optional(input.email);
    let practice_id = local_time::the_practice_id(db)?;
    let existing_source_id = match input.id {
        Some(id) => Some(
            db.conn()
                .query_row(
                    "SELECT referral_source_id FROM referral_provider \
                     WHERE id = ?1 AND practice_id = ?2",
                    params![id, &practice_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .ok_or(ReferralError::UnknownProvider)?,
        ),
        None => None,
    };
    let taken: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM referral_provider \
         WHERE practice_id = ?1 AND name = ?2 COLLATE NOCASE AND id IS NOT ?3)",
        params![&practice_id, name, input.id],
        |row| row.get(0),
    )?;
    if taken {
        return Err(ReferralError::ProviderNameTaken);
    }
    let current_source_id = existing_source_id.flatten();
    let source_name = provider_source_name(name, specialty);
    let referral_source_id = if input.direction.allows_incoming() {
        Some(referral_sources::upsert_provider_source(
            db,
            &practice_id,
            current_source_id.as_deref(),
            &source_name,
            input.retired,
        )?)
    } else if let Some(existing) = current_source_id {
        referral_sources::upsert_provider_source(
            db,
            &practice_id,
            Some(&existing),
            &source_name,
            true,
        )?;
        Some(existing)
    } else {
        None
    };
    let id = match input.id {
        Some(id) => {
            db.conn().execute(
                "UPDATE referral_provider \
                 SET name = ?2, specialty = ?3, practice_name = ?4, phone = ?5, email = ?6, \
                     direction = ?7, referral_source_id = ?8, retired = ?9 \
                 WHERE id = ?1",
                params![
                    id,
                    name,
                    specialty,
                    practice_name,
                    phone,
                    email,
                    input.direction.as_str(),
                    referral_source_id.as_deref(),
                    input.retired,
                ],
            )?;
            id.to_string()
        }
        None => {
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO referral_provider \
                 (id, practice_id, name, specialty, practice_name, phone, email, \
                  direction, referral_source_id, retired) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &id,
                    &practice_id,
                    name,
                    specialty,
                    practice_name,
                    phone,
                    email,
                    input.direction.as_str(),
                    referral_source_id.as_deref(),
                    input.retired,
                ],
            )?;
            id
        }
    };
    commands::audit_success(
        db,
        request,
        SET_REFERRAL_PROVIDER,
        REFERRAL_PROVIDER_TABLE,
        &id,
        None,
        command_id,
    )?;
    Ok(id)
}

pub fn create_outgoing_referral(
    db: &Db,
    request: &CommandRequest,
    input: &NewOutgoingReferral,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, input.chart_id)?;
    commands::run_refusable(
        db,
        CREATE_OUTGOING_REFERRAL,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| write_outgoing_referral(db, request, input, command_id),
    )
}

fn format_insurance_summary(
    carrier: &str,
    plan: &str,
    member_id: Option<&str>,
    group_number: Option<&str>,
) -> String {
    let mut parts = vec![format!("{carrier} · {plan}")];
    if let Some(member) = member_id {
        parts.push(format!("Member {member}"));
    }
    if let Some(group) = group_number {
        parts.push(format!("Group {group}"));
    }
    parts.join(" · ")
}

fn load_coverage_summary(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT carrier.name, insurance_plan.name, coverage.member_id, coverage.group_number \
             FROM coverage \
             JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
             JOIN carrier ON carrier.id = insurance_plan.carrier_id \
             WHERE coverage.id = ?1 AND coverage.chart_id = ?2",
            params![coverage_id, chart_id],
            |row| {
                let carrier: String = row.get(0)?;
                let plan: String = row.get(1)?;
                let member_id: Option<String> = row.get(2)?;
                let group_number: Option<String> = row.get(3)?;
                Ok(format_insurance_summary(
                    &carrier,
                    &plan,
                    member_id.as_deref(),
                    group_number.as_deref(),
                ))
            },
        )
        .optional()
}

fn load_active_coverage(
    db: &Db,
    chart_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT coverage.id, carrier.name, insurance_plan.name, \
                    coverage.member_id, coverage.group_number \
             FROM coverage \
             JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
             JOIN carrier ON carrier.id = insurance_plan.carrier_id \
             WHERE coverage.chart_id = ?1 \
               AND coverage.effective_from <= ?2 \
               AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
             ORDER BY CASE coverage.ordinal WHEN 'primary' THEN 0 ELSE 1 END, coverage.id \
             LIMIT 1",
            params![chart_id, SqlDate(on)],
            |row| {
                let id: String = row.get(0)?;
                let carrier: String = row.get(1)?;
                let plan: String = row.get(2)?;
                let member_id: Option<String> = row.get(3)?;
                let group_number: Option<String> = row.get(4)?;
                Ok((
                    id,
                    format_insurance_summary(
                        &carrier,
                        &plan,
                        member_id.as_deref(),
                        group_number.as_deref(),
                    ),
                ))
            },
        )
        .optional()
}

fn write_outgoing_referral(
    db: &Db,
    request: &CommandRequest,
    input: &NewOutgoingReferral,
    command_id: &Command,
) -> Result<String, ReferralError> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(ReferralError::ReasonRequired);
    }
    let owner = writable_chart(db, input.chart_id).map_err(|failure| match failure {
        ClinicalError::Database(database) => ReferralError::Database(database),
        _ => ReferralError::UnknownChart,
    })?;
    let (practice_id, office_id): (String, String) = db.conn().query_row(
        "SELECT practice_id, home_office_id FROM patient WHERE id = ?1",
        [&owner.patient_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let recipient: Option<(String, bool)> = db
        .conn()
        .query_row(
            "SELECT direction, retired FROM referral_provider \
             WHERE id = ?1 AND practice_id = ?2",
            params![input.recipient_provider_id, &practice_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (direction_raw, retired) = recipient.ok_or(ReferralError::UnknownProvider)?;
    let direction =
        ReferralDirection::parse(&direction_raw).ok_or(ReferralError::UnknownProvider)?;
    if !direction.allows_outgoing() {
        return Err(ReferralError::ProviderWrongDirection);
    }
    if retired {
        return Err(ReferralError::ProviderRetired);
    }
    let dentist_exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM provider WHERE id = ?1 AND practice_id = ?2)",
        params![input.referring_provider_id, &practice_id],
        |row| row.get(0),
    )?;
    if !dentist_exists {
        return Err(ReferralError::UnknownReferringDentist);
    }
    let mut resolved_tooth = trim_optional(input.tooth).map(str::to_string);
    if let Some(plan_item_id) = input.plan_item_id {
        let item_chart = chart_events::plan::item_chart_id(db, plan_item_id)?;
        if item_chart.as_deref() != Some(input.chart_id) {
            return Err(ReferralError::UnknownPlanItem);
        }
        plans::mark_referred_for_outgoing_referral(db, plan_item_id, command_id).map_err(
            |failure| match failure {
                ClinicalError::PlanItemAlreadyCompleted => ReferralError::PlanItemAlreadyCompleted,
                ClinicalError::Database(database) => ReferralError::Database(database),
                _ => ReferralError::UnknownPlanItem,
            },
        )?;
        if resolved_tooth.is_none()
            && let Some((_, tooth)) =
                chart_events::plan::item_chart_effect_and_tooth(db, plan_item_id)?
        {
            resolved_tooth = tooth;
        }
    }
    if let Some(note_id) = input.note_id {
        let note_ok: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM note WHERE id = ?1 AND chart_id = ?2)",
            params![note_id, input.chart_id],
            |row| row.get(0),
        )?;
        if !note_ok {
            return Err(ReferralError::UnknownNote);
        }
    }
    let mut unique_docs = Vec::new();
    let mut seen_docs = BTreeSet::new();
    for doc_id in input.document_ids {
        if !seen_docs.insert(*doc_id) {
            continue;
        }
        let doc_ok: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM document \
             WHERE id = ?1 AND chart_id = ?2 AND status = ?3)",
            params![*doc_id, input.chart_id, REGISTERED_STATUS],
            |row| row.get(0),
        )?;
        if !doc_ok {
            return Err(ReferralError::UnknownDocument);
        }
        unique_docs.push(*doc_id);
    }
    let today = local_time::local_today(db, &office_id)?;
    let sent_on = input.sent_on.unwrap_or(today);
    let (coverage_id, insurance_summary) = match input.coverage_id {
        Some(cov_id) => {
            let summary = load_coverage_summary(db, input.chart_id, cov_id)?
                .ok_or(ReferralError::UnknownCoverage)?;
            (Some(cov_id.to_string()), Some(summary))
        }
        None if input.attach_active_coverage => {
            match load_active_coverage(db, input.chart_id, sent_on)? {
                Some((cov_id, summary)) => (Some(cov_id), Some(summary)),
                None => (None, None),
            }
        }
        None => (None, None),
    };
    let perio_diagnosis_summary =
        crate::perio::latest_staged_diagnosis_summary(db, input.chart_id)?;
    let referral_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO outgoing_referral \
         (id, chart_id, patient_id, office_id, recipient_provider_id, referring_provider_id, \
          plan_item_id, tooth, reason, urgency, status, sent_on, note_id, coverage_id, \
          insurance_summary, perio_diagnosis_summary, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            &referral_id,
            input.chart_id,
            &owner.patient_id,
            &office_id,
            input.recipient_provider_id,
            input.referring_provider_id,
            input.plan_item_id,
            resolved_tooth.as_deref(),
            reason,
            input.urgency.as_str(),
            ReferralState::Sent.as_str(),
            SqlDate(sent_on),
            input.note_id,
            coverage_id.as_deref(),
            insurance_summary.as_deref(),
            perio_diagnosis_summary.as_deref(),
            command_id.id(),
        ],
    )?;
    for doc_id in unique_docs {
        db.conn().execute(
            "INSERT INTO outgoing_referral_document (referral_id, document_id) VALUES (?1, ?2)",
            params![&referral_id, doc_id],
        )?;
    }
    commands::audit_success(
        db,
        request,
        CREATE_OUTGOING_REFERRAL,
        OUTGOING_REFERRAL_TABLE,
        &referral_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(referral_id)
}

pub fn update_outgoing_referral_status(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    update: &OutgoingReferralStatusUpdate,
) -> Result<ReferralState, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    let state_text = commands::run_refusable(
        db,
        UPDATE_OUTGOING_REFERRAL_STATUS,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_status_update(db, request, chart_id, update, command_id),
    )?;
    ReferralState::parse(&state_text)
        .ok_or_else(|| CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn write_status_update(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    update: &OutgoingReferralStatusUpdate,
    command_id: &str,
) -> Result<String, ReferralError> {
    let event = match update.status {
        ReferralState::Scheduled => ReferralEvent::Schedule,
        ReferralState::Lost => ReferralEvent::MarkLost,
        ReferralState::Sent | ReferralState::Completed => {
            return Err(ReferralError::StatusNotUpdatable);
        }
    };
    let stored: Option<(String, String, String, SqlDate)> = db
        .conn()
        .query_row(
            "SELECT patient_id, office_id, status, sent_on FROM outgoing_referral \
             WHERE id = ?1 AND chart_id = ?2",
            params![update.referral_id, chart_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let (patient_id, office_id, status_raw, sent_on) =
        stored.ok_or(ReferralError::UnknownReferral)?;
    let current = ReferralState::parse(&status_raw).ok_or(ReferralError::UnknownReferral)?;
    let next = transition(current, event).map_err(ReferralError::InvalidStatusTransition)?;
    let scheduled_on = match next {
        ReferralState::Scheduled => {
            let day = match update.scheduled_on {
                Some(day) => day,
                None => local_time::local_today(db, &office_id)?,
            };
            if day < sent_on.0 {
                return Err(ReferralError::DateBeforeSent);
            }
            Some(day)
        }
        _ => None,
    };
    db.conn().execute(
        "UPDATE outgoing_referral \
         SET status = ?2, scheduled_on = COALESCE(?3, scheduled_on) \
         WHERE id = ?1",
        params![update.referral_id, next.as_str(), scheduled_on.map(SqlDate)],
    )?;
    commands::audit_success(
        db,
        request,
        UPDATE_OUTGOING_REFERRAL_STATUS,
        OUTGOING_REFERRAL_TABLE,
        update.referral_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(next.as_str().to_string())
}

pub fn file_specialist_report(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    report: &SpecialistReport,
) -> Result<ReferralState, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    let state_text = commands::run_refusable(
        db,
        FILE_SPECIALIST_REPORT,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_specialist_report(db, request, chart_id, report, command_id),
    )?;
    ReferralState::parse(&state_text)
        .ok_or_else(|| CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn existing_finding_for_effect(effect: &str) -> Option<(FindingType, Option<MissingReason>)> {
    match effect {
        "root_canal" => Some((FindingType::ExistingRootCanal, None)),
        "crown" => Some((FindingType::ExistingCrown, None)),
        "implant" => Some((FindingType::ExistingImplant, None)),
        "veneer" => Some((FindingType::ExistingVeneer, None)),
        "post_core" => Some((FindingType::ExistingPostCore, None)),
        "bridge_retainer" => Some((FindingType::ExistingBridgeRetainer, None)),
        "pontic" => Some((FindingType::ExistingPontic, None)),
        "extraction" => Some((FindingType::Missing, Some(MissingReason::Extracted))),
        _ => None,
    }
}

fn record_completed_specialist_finding(
    db: &Db,
    chart_id: &str,
    plan_item_id: &str,
    completed_on: NaiveDate,
    command_id: &Command,
) -> Result<(), ReferralError> {
    let Some((Some(effect), Some(tooth))) =
        chart_events::plan::item_chart_effect_and_tooth(db, plan_item_id)?
    else {
        return Ok(());
    };
    let Some((finding_type, missing_reason)) = existing_finding_for_effect(&effect) else {
        return Ok(());
    };
    let already_recorded: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM finding \
         JOIN anatomical_target target ON target.finding_id = finding.id \
         WHERE finding.chart_id = ?1 AND finding.finding_type = ?2 \
           AND finding.status = ?3 AND target.tooth = ?4)",
        params![
            chart_id,
            finding_type.as_str(),
            clinical::FindingState::Recorded.as_str(),
            &tooth,
        ],
        |row| row.get(0),
    )?;
    if already_recorded {
        return Ok(());
    }
    match clinical::record_finding_in_tx(
        db,
        &RecordedFinding {
            chart_id,
            finding_type: finding_type.as_str(),
            observed_on: completed_on,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some(UNIVERSAL_NUMBERING),
                tooth: Some(&tooth),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
            label: None,
            missing_reason,
            missing_tooth_override: None,
        },
        command_id,
    ) {
        Ok(_) => Ok(()),
        Err(ClinicalError::Database(database)) => Err(ReferralError::Database(database)),
        Err(_) => Ok(()),
    }
}

fn write_specialist_report(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    report: &SpecialistReport,
    command_id: &Command,
) -> Result<String, ReferralError> {
    let summary = report.report_summary.trim();
    if summary.is_empty() {
        return Err(ReferralError::ReportSummaryRequired);
    }
    let stored: Option<(String, String, SqlDate, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT patient_id, status, sent_on, plan_item_id FROM outgoing_referral \
             WHERE id = ?1 AND chart_id = ?2",
            params![report.referral_id, chart_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let (patient_id, status_raw, sent_on, plan_item_id) =
        stored.ok_or(ReferralError::UnknownReferral)?;
    let current = ReferralState::parse(&status_raw).ok_or(ReferralError::UnknownReferral)?;
    let next = transition(current, ReferralEvent::Complete)
        .map_err(ReferralError::InvalidStatusTransition)?;
    if report.completed_on < sent_on.0 {
        return Err(ReferralError::DateBeforeSent);
    }
    if let Some(doc_id) = report.report_document_id {
        let doc_ok: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM document \
             WHERE id = ?1 AND chart_id = ?2 AND status = ?3)",
            params![doc_id, chart_id, REGISTERED_STATUS],
            |row| row.get(0),
        )?;
        if !doc_ok {
            return Err(ReferralError::UnknownDocument);
        }
    }
    db.conn().execute(
        "UPDATE outgoing_referral \
         SET status = ?2, completed_on = ?3, report_summary = ?4, report_document_id = ?5 \
         WHERE id = ?1",
        params![
            report.referral_id,
            next.as_str(),
            SqlDate(report.completed_on),
            summary,
            report.report_document_id,
        ],
    )?;
    if let Some(plan_item_id) = plan_item_id.as_deref() {
        record_completed_specialist_finding(
            db,
            chart_id,
            plan_item_id,
            report.completed_on,
            command_id,
        )?;
    }
    commands::audit_success(
        db,
        request,
        FILE_SPECIALIST_REPORT,
        OUTGOING_REFERRAL_TABLE,
        report.referral_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(next.as_str().to_string())
}

pub(crate) fn plan_item_specialist_completed(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<SpecialistCompletion>> {
    db.conn()
        .query_row(
            "SELECT outgoing_referral.completed_on, referral_provider.name \
             FROM outgoing_referral \
             JOIN referral_provider ON referral_provider.id = outgoing_referral.recipient_provider_id \
             WHERE outgoing_referral.plan_item_id = ?1 \
               AND outgoing_referral.status = ?2 \
             ORDER BY outgoing_referral.completed_on DESC, outgoing_referral.id DESC \
             LIMIT 1",
            params![plan_item_id, ReferralState::Completed.as_str()],
            |row| {
                Ok(SpecialistCompletion {
                    completed_on: row.get::<_, SqlDate>(0)?.0,
                    recipient_name: row.get(1)?,
                })
            },
        )
        .optional()
}

pub fn list_outgoing_referrals(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<OutgoingReferralView>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_OUTGOING_REFERRALS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| {
            let subject = chart_summary::subject_of(db, chart_id)?;
            let sight = PatientSight::of(db, reader.user_id, &subject.patient_id)?;
            let sees_patient = sight.holds(db, Permission::PatientView)?;
            chart_outgoing_referrals(db, chart_id, subject.today, sees_patient)
        },
    )
}

fn document_teeth(db: &Db, teeth_json: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT value FROM json_each(?1) ORDER BY key")?;
    statement
        .query_map([teeth_json], |row| row.get(0))?
        .collect()
}

fn referral_documents(
    db: &Db,
    referral_id: &str,
) -> rusqlite::Result<Vec<ReferralDocumentSummary>> {
    let mut statement = db.conn().prepare(
        "SELECT document.id, document.kind, document.relative_path, \
                document.teeth, document.acquired_on \
         FROM outgoing_referral_document link \
         JOIN document ON document.id = link.document_id \
         WHERE link.referral_id = ?1 \
         ORDER BY document.acquired_on DESC, document.id",
    )?;
    let rows = statement
        .query_map([referral_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<SqlDate>>(4)?.map(|day| day.0),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(document_id, kind, relative_path, teeth_json, acquired_on)| {
                Ok(ReferralDocumentSummary {
                    document_id,
                    kind,
                    relative_path,
                    teeth: document_teeth(db, &teeth_json)?,
                    acquired_on,
                })
            },
        )
        .collect()
}

pub(crate) fn chart_outgoing_referrals(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
    sees_patient: bool,
) -> Result<Vec<OutgoingReferralView>, CommandError> {
    let mut statement = db.conn().prepare(
        "SELECT r.id, r.chart_id, r.patient_id, r.office_id, \
                r.recipient_provider_id, rp.name, rp.specialty, rp.practice_name, \
                r.referring_provider_id, prov.name, r.plan_item_id, r.tooth, \
                r.reason, r.urgency, r.status, r.sent_on, r.scheduled_on, \
                r.completed_on, r.note_id, r.coverage_id, r.insurance_summary, \
                r.report_document_id, r.report_summary, r.perio_diagnosis_summary \
         FROM outgoing_referral r \
         JOIN referral_provider rp ON rp.id = r.recipient_provider_id \
         JOIN provider prov ON prov.id = r.referring_provider_id \
         WHERE r.chart_id = ?1 \
         ORDER BY r.sent_on DESC, r.id DESC",
    )?;
    let rows = statement
        .query_map([chart_id], |row| {
            let urgency_raw: String = row.get(13)?;
            let status_raw: String = row.get(14)?;
            let urgency =
                ReferralUrgency::parse(&urgency_raw).ok_or(rusqlite::Error::InvalidQuery)?;
            let status = ReferralState::parse(&status_raw).ok_or(rusqlite::Error::InvalidQuery)?;
            Ok(OutgoingReferralView {
                id: row.get(0)?,
                chart_id: row.get(1)?,
                patient_id: row.get(2)?,
                office_id: row.get(3)?,
                recipient_provider_id: row.get(4)?,
                recipient_name: row.get(5)?,
                recipient_specialty: row.get(6)?,
                recipient_practice_name: row.get(7)?,
                referring_provider_id: row.get(8)?,
                referring_provider_name: row.get(9)?,
                plan_item_id: row.get(10)?,
                plan_item_text: None,
                tooth: row.get(11)?,
                reason: row.get(12)?,
                urgency,
                status,
                sent_on: row.get::<_, SqlDate>(15)?.0,
                scheduled_on: row.get::<_, Option<SqlDate>>(16)?.map(|day| day.0),
                completed_on: row.get::<_, Option<SqlDate>>(17)?.map(|day| day.0),
                note_id: row.get(18)?,
                coverage_id: if sees_patient { row.get(19)? } else { None },
                insurance_summary: if sees_patient { row.get(20)? } else { None },
                perio_diagnosis_summary: row.get(23)?,
                documents: Vec::new(),
                report_document_id: row.get(21)?,
                report_summary: row.get(22)?,
                allowed_actions: allowed_actions(status),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut views = Vec::with_capacity(rows.len());
    for mut view in rows {
        view.documents = referral_documents(db, &view.id)?;
        if let Some(plan_item_id) = view.plan_item_id.as_deref() {
            view.plan_item_text = Some(chart_summary::item_text(db, plan_item_id, today)?);
        }
        views.push(view);
    }
    Ok(views)
}

pub(crate) struct ResolvedIncomingProvider {
    pub(crate) provider_id: String,
    pub(crate) referral_source_id: String,
}

pub(crate) fn resolve_incoming_provider(
    db: &Db,
    practice_id: &str,
    provider_id: &str,
) -> Result<ResolvedIncomingProvider, ReferralError> {
    let row: Option<(String, Option<String>, bool)> = db
        .conn()
        .query_row(
            "SELECT direction, referral_source_id, retired FROM referral_provider \
             WHERE id = ?1 AND practice_id = ?2",
            params![provider_id, practice_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (direction_raw, source_id, retired) = row.ok_or(ReferralError::UnknownProvider)?;
    let direction =
        ReferralDirection::parse(&direction_raw).ok_or(ReferralError::UnknownProvider)?;
    if !direction.allows_incoming() {
        return Err(ReferralError::ProviderWrongDirection);
    }
    if retired {
        return Err(ReferralError::ProviderRetired);
    }
    let referral_source_id = source_id.ok_or(ReferralError::UnknownProvider)?;
    Ok(ResolvedIncomingProvider {
        provider_id: provider_id.to_string(),
        referral_source_id,
    })
}

pub(crate) fn incoming_provider_for_source(
    db: &Db,
    practice_id: &str,
    referral_source_id: &str,
) -> rusqlite::Result<Option<ResolvedIncomingProvider>> {
    let row: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT id, direction FROM referral_provider \
             WHERE practice_id = ?1 AND referral_source_id = ?2 AND retired = 0 \
             ORDER BY id LIMIT 1",
            params![practice_id, referral_source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(row.and_then(|(provider_id, direction_raw)| {
        let direction = ReferralDirection::parse(&direction_raw)?;
        direction
            .allows_incoming()
            .then(|| ResolvedIncomingProvider {
                provider_id,
                referral_source_id: referral_source_id.to_string(),
            })
    }))
}

pub(crate) fn insert_incoming_referral_row(
    db: &Db,
    patient_id: &str,
    office_id: &str,
    resolved: &ResolvedIncomingProvider,
    reason: Option<&str>,
    received_on: NaiveDate,
    command_id: &str,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    let trimmed_reason = trim_optional(reason);
    db.conn().execute(
        "INSERT INTO incoming_referral \
         (id, patient_id, office_id, referring_provider_id, referral_source_id, \
          reason, received_on, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            &id,
            patient_id,
            office_id,
            &resolved.provider_id,
            &resolved.referral_source_id,
            trimmed_reason,
            SqlDate(received_on),
            command_id,
        ],
    )?;
    Ok(id)
}

pub fn record_incoming_referral(
    db: &Db,
    request: &CommandRequest,
    input: &NewIncomingReferral,
) -> Result<IncomingReferralRecorded, CommandError> {
    let id = commands::run_refusable(
        db,
        RECORD_INCOMING_REFERRAL,
        request,
        EDIT_PATIENT,
        Some(input.patient_id),
        |db, command_id| write_incoming_referral(db, request, input, command_id),
    )?;
    let referral_source_id: String = db.conn().query_row(
        "SELECT referral_source_id FROM incoming_referral WHERE id = ?1",
        [&id],
        |row| row.get(0),
    )?;
    Ok(IncomingReferralRecorded {
        id,
        referral_source_id,
    })
}

fn write_incoming_referral(
    db: &Db,
    request: &CommandRequest,
    input: &NewIncomingReferral,
    command_id: &str,
) -> Result<String, ReferralError> {
    let (practice_id, _) =
        registration::active_patient(db, input.patient_id).map_err(|failure| match failure {
            registration::RegistrationError::Database(database) => {
                ReferralError::Database(database)
            }
            _ => ReferralError::UnknownPatient,
        })?;
    let office_id: String = db.conn().query_row(
        "SELECT home_office_id FROM patient WHERE id = ?1",
        [input.patient_id],
        |row| row.get(0),
    )?;
    let resolved = resolve_incoming_provider(db, &practice_id, input.referring_provider_id)?;
    let today = local_time::local_today(db, &office_id)?;
    let received_on = input.received_on.unwrap_or(today);
    let reason = trim_optional(input.reason);
    let prior_source = referral_sources::patient_referral(db, input.patient_id)?
        .map(|referral| referral.source_id);
    let id = insert_incoming_referral_row(
        db,
        input.patient_id,
        &office_id,
        &resolved,
        reason,
        received_on,
        command_id,
    )?;
    db.conn().execute(
        "UPDATE patient SET referral_source_id = ?2, referral_note = ?3 WHERE id = ?1",
        params![input.patient_id, &resolved.referral_source_id, reason],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(
            "referral_source_id",
            prior_source,
            Some(resolved.referral_source_id.as_str()),
        )],
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_INCOMING_REFERRAL,
        INCOMING_REFERRAL_TABLE,
        &id,
        Some(input.patient_id),
        command_id,
    )?;
    Ok(id)
}

pub fn list_incoming_referrals(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Vec<IncomingReferralView>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_INCOMING_REFERRALS,
        VIEW_PATIENT,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| {
            let _ =
                registration::active_patient(db, patient_id).map_err(|failure| match failure {
                    registration::RegistrationError::Database(database) => {
                        CommandError::Database(database)
                    }
                    _ => CommandError::Referral(ReferralError::UnknownPatient),
                })?;
            patient_incoming_referrals(db, patient_id).map_err(CommandError::Database)
        },
    )
}

pub(crate) fn patient_incoming_referrals(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Vec<IncomingReferralView>> {
    let mut statement = db.conn().prepare(
        "SELECT ir.id, ir.patient_id, ir.office_id, ir.referring_provider_id, \
                rp.name, rp.specialty, rp.practice_name, ir.referral_source_id, rs.name, \
                ir.reason, ir.received_on, ir.consult_report_sent_on, \
                ir.consult_report_summary, u.name \
         FROM incoming_referral ir \
         JOIN referral_provider rp ON rp.id = ir.referring_provider_id \
         JOIN referral_source rs ON rs.id = ir.referral_source_id \
         LEFT JOIN user u ON u.id = ir.consult_report_sent_by \
         WHERE ir.patient_id = ?1 \
         ORDER BY ir.received_on DESC, ir.id DESC",
    )?;
    statement
        .query_map([patient_id], |row| {
            Ok(IncomingReferralView {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                office_id: row.get(2)?,
                referring_provider_id: row.get(3)?,
                referring_provider_name: row.get(4)?,
                referring_provider_specialty: row.get(5)?,
                referring_provider_practice_name: row.get(6)?,
                referral_source_id: row.get(7)?,
                referral_source_name: row.get(8)?,
                reason: row.get(9)?,
                received_on: row.get::<_, SqlDate>(10)?.0,
                consult_report_sent_on: row.get::<_, Option<SqlDate>>(11)?.map(|day| day.0),
                consult_report_summary: row.get(12)?,
                consult_report_sent_by_name: row.get(13)?,
            })
        })?
        .collect()
}

pub fn send_consult_report(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    report: &ConsultReport,
) -> Result<NaiveDate, CommandError> {
    let sent_text = commands::run_refusable(
        db,
        SEND_CONSULT_REPORT,
        request,
        WRITE_NOTES,
        Some(patient_id),
        |db, command_id| write_consult_report(db, request, patient_id, report, command_id),
    )?;
    crate::dates::parse_date(&sent_text)
        .ok_or_else(|| CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn write_consult_report(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    report: &ConsultReport,
    command_id: &str,
) -> Result<String, ReferralError> {
    let summary = report.summary.trim();
    if summary.is_empty() {
        return Err(ReferralError::ConsultSummaryRequired);
    }
    let stored: Option<(String, SqlDate, Option<SqlDate>)> = db
        .conn()
        .query_row(
            "SELECT office_id, received_on, consult_report_sent_on FROM incoming_referral \
             WHERE id = ?1 AND patient_id = ?2",
            params![report.incoming_referral_id, patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (office_id, received_on, already_sent) =
        stored.ok_or(ReferralError::UnknownIncomingReferral)?;
    if already_sent.is_some() {
        return Err(ReferralError::ConsultReportAlreadySent);
    }
    let sent_on = match report.sent_on {
        Some(day) => day,
        None => local_time::local_today(db, &office_id)?,
    };
    if sent_on < received_on.0 {
        return Err(ReferralError::DateBeforeReceived);
    }
    db.conn().execute(
        "UPDATE incoming_referral \
         SET consult_report_sent_on = ?2, consult_report_summary = ?3, consult_report_sent_by = ?4 \
         WHERE id = ?1",
        params![
            report.incoming_referral_id,
            SqlDate(sent_on),
            summary,
            request.user_id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        SEND_CONSULT_REPORT,
        INCOMING_REFERRAL_TABLE,
        report.incoming_referral_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(date_text(sent_on))
}
