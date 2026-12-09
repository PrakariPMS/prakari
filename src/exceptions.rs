use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate};
use prakari_rules::claim_lifecycle::ClaimState;
use prakari_rules::integration_lifecycle::{IntegrationStatus, SyncRecordStatus};
use prakari_rules::lab_case_lifecycle::LabCaseState;
use prakari_rules::patient_record_lifecycle::PatientRecordState;
use prakari_rules::task_lifecycle::{self, TaskAction, TaskPriority, TaskState};
use prakari_rules::visit_state::{
    self, AppointmentConfirmation, AppointmentStatus, VisitAction, VisitCtx, VisitState,
};
use rusqlite::params;

use crate::chart_events;
use crate::commands::{self, CommandError, CommandRequest, ReadOutcome, Reader};
use crate::dates::{date_text, instant_text, parse_date};
use crate::db::Db;
use crate::history::HistoryState;
use crate::local_time;
use crate::payment_plans::{self, InstallmentStanding};
use crate::permissions::{self, Access, Permission};

const SET_EXCEPTION_THRESHOLDS: &str = "set_exception_thresholds";
const DAILY_EXCEPTIONS: &str = "daily_exceptions";
const EXCEPTION_THRESHOLD_TABLE: &str = "exception_threshold";
const PATIENT_TABLE: &str = "patient";
const BENEFITS_CONFIRMED: &str = "benefits_confirmed";
const HISTORY_ACK_WINDOW_DAYS: u64 = 365;
const APPEAL_URGENT_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExceptionKind {
    UnconfirmedVisits,
    UnacknowledgedMedicalAlerts,
    OverdueLabCases,
    EligibilityReverification,
    UnsignedClinicalNotes,
    AgedOrDeniedClaims,
    OverduePaymentPlans,
    IntegrationSyncFailures,
    OverdueStaffTasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThresholdDirection {
    Lookahead,
    Aging,
}

impl ExceptionKind {
    pub const ALL: [ExceptionKind; 9] = [
        ExceptionKind::UnconfirmedVisits,
        ExceptionKind::UnacknowledgedMedicalAlerts,
        ExceptionKind::OverdueLabCases,
        ExceptionKind::EligibilityReverification,
        ExceptionKind::UnsignedClinicalNotes,
        ExceptionKind::AgedOrDeniedClaims,
        ExceptionKind::OverduePaymentPlans,
        ExceptionKind::IntegrationSyncFailures,
        ExceptionKind::OverdueStaffTasks,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ExceptionKind::UnconfirmedVisits => "unconfirmed_visits",
            ExceptionKind::UnacknowledgedMedicalAlerts => "unacknowledged_medical_alerts",
            ExceptionKind::OverdueLabCases => "overdue_lab_cases",
            ExceptionKind::EligibilityReverification => "eligibility_reverification",
            ExceptionKind::UnsignedClinicalNotes => "unsigned_clinical_notes",
            ExceptionKind::AgedOrDeniedClaims => "aged_or_denied_claims",
            ExceptionKind::OverduePaymentPlans => "overdue_payment_plans",
            ExceptionKind::IntegrationSyncFailures => "integration_sync_failures",
            ExceptionKind::OverdueStaffTasks => "overdue_staff_tasks",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "unconfirmed_visits" => Some(ExceptionKind::UnconfirmedVisits),
            "unacknowledged_medical_alerts" => Some(ExceptionKind::UnacknowledgedMedicalAlerts),
            "overdue_lab_cases" => Some(ExceptionKind::OverdueLabCases),
            "eligibility_reverification" => Some(ExceptionKind::EligibilityReverification),
            "unsigned_clinical_notes" => Some(ExceptionKind::UnsignedClinicalNotes),
            "aged_or_denied_claims" => Some(ExceptionKind::AgedOrDeniedClaims),
            "overdue_payment_plans" => Some(ExceptionKind::OverduePaymentPlans),
            "integration_sync_failures" => Some(ExceptionKind::IntegrationSyncFailures),
            "overdue_staff_tasks" => Some(ExceptionKind::OverdueStaffTasks),
            _ => None,
        }
    }

    pub fn direction(self) -> ThresholdDirection {
        match self {
            ExceptionKind::UnconfirmedVisits
            | ExceptionKind::UnacknowledgedMedicalAlerts
            | ExceptionKind::EligibilityReverification => ThresholdDirection::Lookahead,
            ExceptionKind::OverdueLabCases
            | ExceptionKind::UnsignedClinicalNotes
            | ExceptionKind::AgedOrDeniedClaims
            | ExceptionKind::OverduePaymentPlans
            | ExceptionKind::IntegrationSyncFailures
            | ExceptionKind::OverdueStaffTasks => ThresholdDirection::Aging,
        }
    }

    pub fn default_threshold(self) -> ExceptionThreshold {
        let (fyi, important, urgent) = match self {
            ExceptionKind::UnconfirmedVisits => (3, 2, 1),
            ExceptionKind::UnacknowledgedMedicalAlerts => (3, 1, 0),
            ExceptionKind::OverdueLabCases => (0, 1, 3),
            ExceptionKind::EligibilityReverification => (7, 3, 1),
            ExceptionKind::UnsignedClinicalNotes => (1, 3, 7),
            ExceptionKind::AgedOrDeniedClaims => (15, 30, 45),
            ExceptionKind::OverduePaymentPlans => (1, 15, 30),
            ExceptionKind::IntegrationSyncFailures => (0, 1, 3),
            ExceptionKind::OverdueStaffTasks => (0, 2, 5),
        };
        ExceptionThreshold {
            kind: self,
            direction: self.direction(),
            fyi_threshold: fyi,
            important_threshold: important,
            urgent_threshold: urgent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExceptionSeverity {
    Fyi,
    Important,
    Urgent,
}

impl ExceptionSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            ExceptionSeverity::Fyi => "fyi",
            ExceptionSeverity::Important => "important",
            ExceptionSeverity::Urgent => "urgent",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "fyi" => Some(ExceptionSeverity::Fyi),
            "important" => Some(ExceptionSeverity::Important),
            "urgent" => Some(ExceptionSeverity::Urgent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionTargetKind {
    Appointment,
    LabCase,
    Note,
    Claim,
    PaymentPlan,
    Integration,
    StaffTask,
}

impl ExceptionTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ExceptionTargetKind::Appointment => "appointment",
            ExceptionTargetKind::LabCase => "lab_case",
            ExceptionTargetKind::Note => "note",
            ExceptionTargetKind::Claim => "claim",
            ExceptionTargetKind::PaymentPlan => "payment_plan",
            ExceptionTargetKind::Integration => "integration",
            ExceptionTargetKind::StaffTask => "staff_task",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionAction {
    ConfirmVisit,
    OpenSchedule,
    OpenChart,
    SignNote,
    OpenPatient,
    VerifyCoverage,
    OpenClaims,
    OpenLedger,
    OpenIntegrations,
    OpenTasks,
    CompleteTask,
}

impl ExceptionAction {
    pub fn as_str(self) -> &'static str {
        match self {
            ExceptionAction::ConfirmVisit => "confirm_visit",
            ExceptionAction::OpenSchedule => "open_schedule",
            ExceptionAction::OpenChart => "open_chart",
            ExceptionAction::SignNote => "sign_note",
            ExceptionAction::OpenPatient => "open_patient",
            ExceptionAction::VerifyCoverage => "verify_coverage",
            ExceptionAction::OpenClaims => "open_claims",
            ExceptionAction::OpenLedger => "open_ledger",
            ExceptionAction::OpenIntegrations => "open_integrations",
            ExceptionAction::OpenTasks => "open_tasks",
            ExceptionAction::CompleteTask => "complete_task",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExceptionThreshold {
    pub kind: ExceptionKind,
    pub direction: ThresholdDirection,
    pub fyi_threshold: i64,
    pub important_threshold: i64,
    pub urgent_threshold: i64,
}

impl ExceptionThreshold {
    pub fn classify(self, value: i64) -> Option<ExceptionSeverity> {
        match self.direction {
            ThresholdDirection::Aging => {
                if value >= self.urgent_threshold {
                    Some(ExceptionSeverity::Urgent)
                } else if value >= self.important_threshold {
                    Some(ExceptionSeverity::Important)
                } else if value >= self.fyi_threshold {
                    Some(ExceptionSeverity::Fyi)
                } else {
                    None
                }
            }
            ThresholdDirection::Lookahead => {
                if value <= self.urgent_threshold {
                    Some(ExceptionSeverity::Urgent)
                } else if value <= self.important_threshold {
                    Some(ExceptionSeverity::Important)
                } else if value <= self.fyi_threshold {
                    Some(ExceptionSeverity::Fyi)
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThresholdUpdate {
    pub kind: ExceptionKind,
    pub fyi_threshold: i64,
    pub important_threshold: i64,
    pub urgent_threshold: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionItem {
    pub kind: ExceptionKind,
    pub severity: ExceptionSeverity,
    pub summary: String,
    pub target_kind: ExceptionTargetKind,
    pub target_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub chart_id: Option<String>,
    pub age_days: i64,
    pub count: i64,
    pub allowed_actions: Vec<ExceptionAction>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DailyExceptionsFilter<'a> {
    pub office_id: Option<&'a str>,
    pub kind: Option<ExceptionKind>,
    pub severity: Option<ExceptionSeverity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyExceptionsFeed {
    pub thresholds: Vec<ExceptionThreshold>,
    pub urgent_count: usize,
    pub important_count: usize,
    pub fyi_count: usize,
    pub items: Vec<ExceptionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExceptionRefusal {
    EmptyUpdates,
    DuplicateKind(ExceptionKind),
    NegativeThreshold(ExceptionKind),
    InvalidThresholdOrder(ExceptionKind),
    UnknownOffice,
}

#[derive(Debug)]
pub enum ExceptionError {
    Refused(ExceptionRefusal),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ExceptionError {
    fn from(failure: rusqlite::Error) -> Self {
        ExceptionError::Database(failure)
    }
}

impl From<ExceptionError> for CommandError {
    fn from(failure: ExceptionError) -> Self {
        match failure {
            ExceptionError::Database(inner) => CommandError::Database(inner),
            other => CommandError::Exception(other),
        }
    }
}

pub fn set_exception_thresholds(
    db: &Db,
    request: &CommandRequest,
    updates: &[ThresholdUpdate],
) -> Result<Vec<ExceptionThreshold>, CommandError> {
    commands::run_refusable_practice_wide(
        db,
        SET_EXCEPTION_THRESHOLDS,
        request,
        Permission::SetupOffice,
        None,
        |db, command_id| {
            validate_updates(updates)?;
            let now = instant_text(db.now_utc());
            for update in updates {
                db.conn().execute(
                    "INSERT INTO exception_threshold \
                     (kind, fyi_threshold, important_threshold, urgent_threshold, \
                      updated_at, updated_by_user_id, command_id) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                     ON CONFLICT (kind) DO UPDATE SET \
                       fyi_threshold = excluded.fyi_threshold, \
                       important_threshold = excluded.important_threshold, \
                       urgent_threshold = excluded.urgent_threshold, \
                       updated_at = excluded.updated_at, \
                       updated_by_user_id = excluded.updated_by_user_id, \
                       command_id = excluded.command_id",
                    params![
                        update.kind.as_str(),
                        update.fyi_threshold,
                        update.important_threshold,
                        update.urgent_threshold,
                        now,
                        request.user_id,
                        command_id.id(),
                    ],
                )?;
            }
            commands::audit_success(
                db,
                request,
                SET_EXCEPTION_THRESHOLDS,
                EXCEPTION_THRESHOLD_TABLE,
                EXCEPTION_THRESHOLD_TABLE,
                None,
                command_id.id(),
            )?;
            Ok::<String, ExceptionError>(EXCEPTION_THRESHOLD_TABLE.to_string())
        },
    )?;
    load_thresholds(db).map_err(CommandError::Database)
}

pub fn exception_thresholds(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<ExceptionThreshold>, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    load_thresholds(db).map_err(CommandError::Database)
}

pub fn daily_exceptions(
    db: &Db,
    reader: &Reader,
    filter: &DailyExceptionsFilter,
) -> Result<DailyExceptionsFeed, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    if !caller_has_schedule_view(db, reader.user_id, filter.office_id)? {
        let (target_table, target_id) = match filter.office_id {
            Some(office_id) => ("office", office_id),
            None => ("query", DAILY_EXCEPTIONS),
        };
        commands::audit_read(
            db,
            reader.user_id,
            DAILY_EXCEPTIONS,
            target_table,
            target_id,
            None,
            ReadOutcome::Denied(Permission::ScheduleView),
        )?;
        return Err(CommandError::Forbidden {
            permission: Permission::ScheduleView,
        });
    }
    if let Some(office_id) = filter.office_id {
        let exists: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM office WHERE id = ?1)",
            [office_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(CommandError::Exception(ExceptionError::Refused(
                ExceptionRefusal::UnknownOffice,
            )));
        }
    }

    let thresholds = load_thresholds(db)?;
    let threshold_map: BTreeMap<ExceptionKind, ExceptionThreshold> = thresholds
        .iter()
        .copied()
        .map(|row| (row.kind, row))
        .collect();

    let scope_offices = selected_offices(db, filter.office_id)?;
    let perms = CallerPermissions::load(db, reader.user_id, &scope_offices)?;
    let today_by_office = office_today_map(db, &scope_offices)?;

    let mut items = Vec::new();
    let wants = |kind: ExceptionKind| filter.kind.is_none_or(|selected| selected == kind);

    if wants(ExceptionKind::UnconfirmedVisits) {
        collect_unconfirmed_visits(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::UnconfirmedVisits],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::UnacknowledgedMedicalAlerts) {
        collect_unacknowledged_medical_alerts(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::UnacknowledgedMedicalAlerts],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::OverdueLabCases) {
        collect_overdue_lab_cases(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::OverdueLabCases],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::EligibilityReverification) {
        collect_eligibility_reverification(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::EligibilityReverification],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::UnsignedClinicalNotes) {
        collect_unsigned_clinical_notes(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::UnsignedClinicalNotes],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::AgedOrDeniedClaims) {
        collect_aged_or_denied_claims(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::AgedOrDeniedClaims],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::OverduePaymentPlans) {
        collect_overdue_payment_plans(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::OverduePaymentPlans],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::IntegrationSyncFailures) {
        collect_integration_sync_failures(
            db,
            &perms,
            threshold_map[&ExceptionKind::IntegrationSyncFailures],
            &mut items,
        )?;
    }
    if wants(ExceptionKind::OverdueStaffTasks) {
        collect_overdue_staff_tasks(
            db,
            &perms,
            &today_by_office,
            threshold_map[&ExceptionKind::OverdueStaffTasks],
            &mut items,
        )?;
    }

    if let Some(severity) = filter.severity {
        items.retain(|item| item.severity == severity);
    }

    items.sort_by(compare_items);

    let audited_patients: BTreeSet<String> = items
        .iter()
        .filter_map(|item| item.patient_id.clone())
        .collect();
    if !audited_patients.is_empty() {
        db.in_transaction(|db| {
            for patient_id in &audited_patients {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    DAILY_EXCEPTIONS,
                    PATIENT_TABLE,
                    patient_id,
                    patient_id,
                )?;
            }
            Ok::<(), rusqlite::Error>(())
        })?;
    }

    let mut urgent_count = 0_usize;
    let mut important_count = 0_usize;
    let mut fyi_count = 0_usize;
    for item in &items {
        match item.severity {
            ExceptionSeverity::Urgent => urgent_count += 1,
            ExceptionSeverity::Important => important_count += 1,
            ExceptionSeverity::Fyi => fyi_count += 1,
        }
    }

    Ok(DailyExceptionsFeed {
        thresholds,
        urgent_count,
        important_count,
        fyi_count,
        items,
    })
}

fn validate_updates(updates: &[ThresholdUpdate]) -> Result<(), ExceptionError> {
    if updates.is_empty() {
        return Err(ExceptionError::Refused(ExceptionRefusal::EmptyUpdates));
    }
    let mut seen: BTreeSet<ExceptionKind> = BTreeSet::new();
    for update in updates {
        if seen.contains(&update.kind) {
            return Err(ExceptionError::Refused(ExceptionRefusal::DuplicateKind(
                update.kind,
            )));
        }
        seen.extend([update.kind]);
        if update.fyi_threshold < 0 || update.important_threshold < 0 || update.urgent_threshold < 0
        {
            return Err(ExceptionError::Refused(
                ExceptionRefusal::NegativeThreshold(update.kind),
            ));
        }
        let ordered = match update.kind.direction() {
            ThresholdDirection::Aging => {
                update.fyi_threshold <= update.important_threshold
                    && update.important_threshold <= update.urgent_threshold
            }
            ThresholdDirection::Lookahead => {
                update.urgent_threshold <= update.important_threshold
                    && update.important_threshold <= update.fyi_threshold
            }
        };
        if !ordered {
            return Err(ExceptionError::Refused(
                ExceptionRefusal::InvalidThresholdOrder(update.kind),
            ));
        }
    }
    Ok(())
}

fn load_thresholds(db: &Db) -> rusqlite::Result<Vec<ExceptionThreshold>> {
    let mut statement = db.conn().prepare(
        "SELECT kind, fyi_threshold, important_threshold, urgent_threshold \
         FROM exception_threshold",
    )?;
    let stored: BTreeMap<ExceptionKind, ExceptionThreshold> = statement
        .query_map([], |row| {
            let raw_kind: String = row.get(0)?;
            Ok((
                raw_kind,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|(raw_kind, fyi, important, urgent)| {
            let kind = ExceptionKind::parse(&raw_kind)?;
            Some((
                kind,
                ExceptionThreshold {
                    kind,
                    direction: kind.direction(),
                    fyi_threshold: fyi,
                    important_threshold: important,
                    urgent_threshold: urgent,
                },
            ))
        })
        .collect();
    Ok(ExceptionKind::ALL
        .into_iter()
        .map(|kind| {
            stored
                .get(&kind)
                .copied()
                .unwrap_or_else(|| kind.default_threshold())
        })
        .collect())
}

fn caller_has_schedule_view(
    db: &Db,
    user_id: &str,
    office_id: Option<&str>,
) -> rusqlite::Result<bool> {
    match office_id {
        Some(oid) => permissions::permits(
            db,
            user_id,
            &Access {
                permission: Permission::ScheduleView,
                office_id: Some(oid),
            },
        ),
        None => {
            Ok(permissions::held_at_any_office(db, user_id)?.contains(&Permission::ScheduleView))
        }
    }
}

fn selected_offices(db: &Db, office_id: Option<&str>) -> rusqlite::Result<Vec<String>> {
    if let Some(oid) = office_id {
        return Ok(vec![oid.to_string()]);
    }
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect()
}

fn office_today_map(
    db: &Db,
    offices: &[String],
) -> Result<BTreeMap<String, NaiveDate>, CommandError> {
    let mut pairs = Vec::with_capacity(offices.len());
    for office_id in offices {
        let today = local_time::local_today(db, office_id).map_err(|_| {
            CommandError::Exception(ExceptionError::Refused(ExceptionRefusal::UnknownOffice))
        })?;
        pairs.push((office_id.clone(), today));
    }
    Ok(pairs.into_iter().collect())
}

struct CallerPermissions {
    schedule_view: BTreeSet<String>,
    schedule_book: BTreeSet<String>,
    patient_view: BTreeSet<String>,
    patient_edit: BTreeSet<String>,
    chart_view: BTreeSet<String>,
    note_view: BTreeSet<String>,
    note_sign: BTreeSet<String>,
    claim_view: BTreeSet<String>,
    money_view_ledger: BTreeSet<String>,
    setup_office: bool,
}

impl CallerPermissions {
    fn load(db: &Db, user_id: &str, offices: &[String]) -> rusqlite::Result<Self> {
        let load_set = |permission: Permission| -> rusqlite::Result<BTreeSet<String>> {
            let mut held = Vec::new();
            for office_id in offices {
                if permissions::permits(
                    db,
                    user_id,
                    &Access {
                        permission,
                        office_id: Some(office_id),
                    },
                )? {
                    held.push(office_id.clone());
                }
            }
            Ok(held.into_iter().collect())
        };
        Ok(CallerPermissions {
            schedule_view: load_set(Permission::ScheduleView)?,
            schedule_book: load_set(Permission::ScheduleBook)?,
            patient_view: load_set(Permission::PatientView)?,
            patient_edit: load_set(Permission::PatientEdit)?,
            chart_view: load_set(Permission::ChartView)?,
            note_view: load_set(Permission::NoteView)?,
            note_sign: load_set(Permission::NoteSign)?,
            claim_view: load_set(Permission::ClaimView)?,
            money_view_ledger: load_set(Permission::MoneyViewLedger)?,
            setup_office: permissions::permits_practice_wide(db, user_id, Permission::SetupOffice)?,
        })
    }
}

fn compare_items(left: &ExceptionItem, right: &ExceptionItem) -> Ordering {
    right
        .severity
        .cmp(&left.severity)
        .then_with(|| left.kind.cmp(&right.kind))
        .then_with(|| match left.kind.direction() {
            ThresholdDirection::Aging => right.age_days.cmp(&left.age_days),
            ThresholdDirection::Lookahead => left.age_days.cmp(&right.age_days),
        })
        .then_with(|| left.target_id.cmp(&right.target_id))
}

fn collect_unconfirmed_visits(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT appt.id, appt.office_id, appt.chart_id, patient.id, \
                person.last_name || ', ' || person.first_name, \
                substr(appt.starts_local, 1, 10), appt.confirmation, appt.flow \
         FROM appointment appt \
         JOIN chart ON chart.id = appt.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appt.status = ?1 \
           AND appt.confirmation <> ?2 \
           AND patient.record_state = ?3",
    )?;
    let rows = statement
        .query_map(
            params![
                AppointmentStatus::Scheduled.as_str(),
                AppointmentConfirmation::Confirmed.as_str(),
                PatientRecordState::Active.as_str(),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (
        appt_id,
        office_id,
        chart_id,
        patient_id,
        patient_name,
        visit_day_text,
        conf_raw,
        flow_raw,
    ) in rows
    {
        if !perms.schedule_view.contains(&office_id) || !perms.patient_view.contains(&office_id) {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(visit_day) = parse_date(&visit_day_text) else {
            continue;
        };
        let days_until = (visit_day - today).num_days();
        if days_until < 0 {
            continue;
        }
        let Some(flow) = visit_state::parse_flow_column(&flow_raw) else {
            continue;
        };
        if flow.is_some() {
            continue;
        }
        let Some(severity) = threshold.classify(days_until) else {
            continue;
        };
        let mut actions = Vec::new();
        if perms.schedule_book.contains(&office_id)
            && let Some(confirmation) = AppointmentConfirmation::from_stored(&conf_raw)
            && visit_state::allowed_actions(
                VisitState {
                    status: AppointmentStatus::Scheduled,
                    flow,
                    confirmation,
                },
                VisitCtx {
                    is_today: days_until == 0,
                    completed_by_import: false,
                    existing: true,
                    already_replaced: false,
                    has_visit_type: true,
                },
            )
            .contains(&VisitAction::Confirm)
        {
            actions.push(ExceptionAction::ConfirmVisit);
        }
        actions.push(ExceptionAction::OpenSchedule);
        let when = if days_until == 0 {
            "today".to_string()
        } else if days_until == 1 {
            "tomorrow".to_string()
        } else {
            format!("in {days_until}d ({visit_day_text})")
        };
        out.push(ExceptionItem {
            kind: ExceptionKind::UnconfirmedVisits,
            severity,
            summary: format!("{patient_name}: unconfirmed visit {when}"),
            target_kind: ExceptionTargetKind::Appointment,
            target_id: appt_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days: days_until,
            count: 1,
            allowed_actions: actions,
        });
    }
    Ok(())
}

fn collect_unacknowledged_medical_alerts(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT appt.id, appt.office_id, appt.chart_id, patient.id, \
                person.last_name || ', ' || person.first_name, \
                substr(appt.starts_local, 1, 10), \
                (SELECT COUNT(*) FROM allergy a WHERE a.chart_id = appt.chart_id AND a.status = ?2) \
                  + (SELECT COUNT(*) FROM risk_flag r WHERE r.chart_id = appt.chart_id AND r.status = ?2), \
                (SELECT MAX(signed_on) FROM medical_history_acknowledgment m WHERE m.chart_id = appt.chart_id) \
         FROM appointment appt \
         JOIN chart ON chart.id = appt.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appt.status = ?1 \
           AND patient.record_state = ?3",
    )?;
    let rows = statement
        .query_map(
            params![
                AppointmentStatus::Scheduled.as_str(),
                HistoryState::Active.as_str(),
                PatientRecordState::Active.as_str(),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (
        appt_id,
        office_id,
        chart_id,
        patient_id,
        patient_name,
        visit_day_text,
        alert_count,
        last_ack,
    ) in rows
    {
        if alert_count <= 0
            || !perms.schedule_view.contains(&office_id)
            || !perms.chart_view.contains(&office_id)
            || !perms.patient_view.contains(&office_id)
        {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(visit_day) = parse_date(&visit_day_text) else {
            continue;
        };
        let days_until = (visit_day - today).num_days();
        if days_until < 0 {
            continue;
        }
        let Some(severity) = threshold.classify(days_until) else {
            continue;
        };
        let cutoff = today
            .checked_sub_days(Days::new(HISTORY_ACK_WINDOW_DAYS))
            .unwrap_or(today);
        let acknowledged = last_ack
            .as_deref()
            .and_then(parse_date)
            .is_some_and(|signed| signed >= cutoff);
        if acknowledged {
            continue;
        }
        out.push(ExceptionItem {
            kind: ExceptionKind::UnacknowledgedMedicalAlerts,
            severity,
            summary: format!(
                "{patient_name}: {alert_count} unacknowledged medical alert(s) for {visit_day_text}"
            ),
            target_kind: ExceptionTargetKind::Appointment,
            target_id: appt_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days: days_until,
            count: alert_count,
            allowed_actions: vec![ExceptionAction::OpenChart],
        });
    }
    Ok(())
}

fn collect_overdue_lab_cases(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT lc.id, COALESCE(appt.office_id, patient.home_office_id), lc.chart_id, \
                patient.id, person.last_name || ', ' || person.first_name, \
                lab.name, lc.material, lc.due_on \
         FROM lab_case lc \
         JOIN lab ON lab.id = lc.lab_id \
         JOIN chart ON chart.id = lc.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN appointment appt ON appt.id = lc.appointment_id \
         WHERE lc.stage <> ?1 \
           AND patient.record_state = ?2",
    )?;
    let rows = statement
        .query_map(
            params![
                LabCaseState::Received.as_str(),
                PatientRecordState::Active.as_str(),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (case_id, office_id, chart_id, patient_id, patient_name, lab_name, material, due_text) in
        rows
    {
        if !perms.schedule_view.contains(&office_id)
            || !perms.chart_view.contains(&office_id)
            || !perms.patient_view.contains(&office_id)
        {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(due_on) = parse_date(&due_text) else {
            continue;
        };
        let overdue_days = (today - due_on).num_days();
        if overdue_days < 0 {
            continue;
        }
        let Some(severity) = threshold.classify(overdue_days) else {
            continue;
        };
        out.push(ExceptionItem {
            kind: ExceptionKind::OverdueLabCases,
            severity,
            summary: format!(
                "{patient_name}: {material} at {lab_name} due {due_text} ({overdue_days}d overdue)"
            ),
            target_kind: ExceptionTargetKind::LabCase,
            target_id: case_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days: overdue_days,
            count: 1,
            allowed_actions: vec![ExceptionAction::OpenChart],
        });
    }
    Ok(())
}

fn collect_eligibility_reverification(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT appt.id, appt.office_id, appt.chart_id, patient.id, \
                person.last_name || ', ' || person.first_name, \
                substr(appt.starts_local, 1, 10), carrier.name, plan.name \
         FROM appointment appt \
         JOIN chart ON chart.id = appt.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN coverage cov ON cov.chart_id = appt.chart_id \
           AND cov.effective_from <= substr(appt.starts_local, 1, 10) \
           AND (cov.effective_to IS NULL OR cov.effective_to > substr(appt.starts_local, 1, 10)) \
         JOIN insurance_plan plan ON plan.id = cov.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE appt.status = ?1 \
           AND patient.record_state = ?2 \
           AND NOT EXISTS ( \
             SELECT 1 FROM coverage_verification cv \
             WHERE cv.coverage_id = cov.id \
               AND cv.position = (SELECT MAX(cv2.position) FROM coverage_verification cv2 WHERE cv2.coverage_id = cov.id) \
               AND cv.outcome = ?3 \
               AND cv.verified_on >= cov.effective_from \
           )",
    )?;
    let rows = statement
        .query_map(
            params![
                AppointmentStatus::Scheduled.as_str(),
                PatientRecordState::Active.as_str(),
                BENEFITS_CONFIRMED,
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut seen_appointments: BTreeSet<String> = BTreeSet::new();
    for (appt_id, office_id, chart_id, patient_id, patient_name, visit_day_text, carrier, plan) in
        rows
    {
        if seen_appointments.contains(&appt_id)
            || !perms.schedule_view.contains(&office_id)
            || !perms.patient_view.contains(&office_id)
            || !perms.claim_view.contains(&office_id)
        {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(visit_day) = parse_date(&visit_day_text) else {
            continue;
        };
        let days_until = (visit_day - today).num_days();
        if days_until < 0 {
            continue;
        }
        let Some(severity) = threshold.classify(days_until) else {
            continue;
        };
        seen_appointments.extend([appt_id.clone()]);
        let mut actions = Vec::new();
        if perms.patient_edit.contains(&office_id) {
            actions.push(ExceptionAction::VerifyCoverage);
        }
        actions.push(ExceptionAction::OpenPatient);
        out.push(ExceptionItem {
            kind: ExceptionKind::EligibilityReverification,
            severity,
            summary: format!(
                "{patient_name}: verify {carrier} {plan} eligibility before {visit_day_text}"
            ),
            target_kind: ExceptionTargetKind::Appointment,
            target_id: appt_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days: days_until,
            count: 1,
            allowed_actions: actions,
        });
    }
    Ok(())
}

fn collect_unsigned_clinical_notes(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT n.id, patient.home_office_id, n.chart_id, patient.id, \
                person.last_name || ', ' || person.first_name, \
                n.revision_event_id \
         FROM note n \
         JOIN chart ON chart.id = n.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE n.signed_event_id IS NULL \
           AND patient.record_state = ?1",
    )?;
    let rows = statement
        .query_map(params![PatientRecordState::Active.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (note_id, office_id, chart_id, patient_id, patient_name, revision_event_id) in rows {
        if !perms.note_view.contains(&office_id) || !perms.patient_view.contains(&office_id) {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(recorded_at) = chart_events::recorded_at_of(db, &revision_event_id)? else {
            continue;
        };
        let created_day_text = recorded_at.get(..10).unwrap_or("");
        let Some(created_day) = parse_date(created_day_text) else {
            continue;
        };
        let age_days = (today - created_day).num_days().max(0);
        let Some(severity) = threshold.classify(age_days) else {
            continue;
        };
        let mut actions = Vec::new();
        if perms.note_sign.contains(&office_id) {
            actions.push(ExceptionAction::SignNote);
        }
        actions.push(ExceptionAction::OpenChart);
        out.push(ExceptionItem {
            kind: ExceptionKind::UnsignedClinicalNotes,
            severity,
            summary: format!("{patient_name}: unsigned clinical note ({age_days}d old)"),
            target_kind: ExceptionTargetKind::Note,
            target_id: note_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days,
            count: 1,
            allowed_actions: actions,
        });
    }
    Ok(())
}

fn collect_aged_or_denied_claims(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT c.id, \
                COALESCE((SELECT p.office_id FROM claim_line cl JOIN procedure p ON p.id = cl.procedure_id WHERE cl.claim_id = c.id LIMIT 1), patient.home_office_id), \
                c.chart_id, patient.id, person.last_name || ', ' || person.first_name, \
                carrier.name, c.status, c.submitted_at, c.last_event_id, c.appeal_due_on \
         FROM claim c \
         JOIN carrier ON carrier.id = c.carrier_id \
         JOIN chart ON chart.id = c.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE c.status NOT IN (?1, ?2) \
           AND patient.record_state = ?3",
    )?;
    let rows = statement
        .query_map(
            params![
                ClaimState::Closed.as_str(),
                ClaimState::Discarded.as_str(),
                PatientRecordState::Active.as_str(),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, Option<String>>(9)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (
        claim_id,
        office_id,
        chart_id,
        patient_id,
        patient_name,
        carrier_name,
        status_raw,
        submitted_at,
        last_event_id,
        appeal_due_on,
    ) in rows
    {
        if !perms.claim_view.contains(&office_id) || !perms.patient_view.contains(&office_id) {
            continue;
        }
        let Some(recorded_at) = chart_events::recorded_at_of(db, &last_event_id)? else {
            continue;
        };
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(state) = ClaimState::parse(&status_raw) else {
            continue;
        };
        let anchor_text = submitted_at.as_deref().unwrap_or(&recorded_at);
        let anchor_day = anchor_text.get(..10).and_then(parse_date).unwrap_or(today);
        let age_days = (today - anchor_day).num_days().max(0);
        let is_refused = matches!(state, ClaimState::Denied | ClaimState::Rejected);
        let appeal_urgent = appeal_due_on
            .as_deref()
            .and_then(parse_date)
            .is_some_and(|due| (due - today).num_days() <= APPEAL_URGENT_DAYS);
        let severity = match threshold.classify(age_days) {
            Some(classified) => {
                if appeal_urgent {
                    ExceptionSeverity::Urgent
                } else if is_refused && classified < ExceptionSeverity::Important {
                    ExceptionSeverity::Important
                } else {
                    classified
                }
            }
            None if appeal_urgent => ExceptionSeverity::Urgent,
            None if is_refused => ExceptionSeverity::Important,
            None => continue,
        };
        let summary = if is_refused {
            format!(
                "{patient_name}: {carrier_name} claim {} ({age_days}d)",
                state.as_str()
            )
        } else {
            format!(
                "{patient_name}: {carrier_name} claim aged {age_days}d ({})",
                state.as_str()
            )
        };
        out.push(ExceptionItem {
            kind: ExceptionKind::AgedOrDeniedClaims,
            severity,
            summary,
            target_kind: ExceptionTargetKind::Claim,
            target_id: claim_id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days,
            count: 1,
            allowed_actions: vec![ExceptionAction::OpenClaims],
        });
    }
    Ok(())
}

fn collect_overdue_payment_plans(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> Result<(), CommandError> {
    let mut statement = db.conn().prepare(
        "SELECT plan.responsible_person_id, plan.chart_id, chart.patient_id, \
                person.last_name || ', ' || person.first_name, patient.home_office_id \
         FROM payment_plan plan \
         JOIN chart ON chart.id = plan.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE plan.ended_on IS NULL \
           AND patient.record_state = ?1",
    )?;
    let rows = statement
        .query_map(params![PatientRecordState::Active.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (responsible_person_id, chart_id, patient_id, patient_name, office_id) in rows {
        if !perms.money_view_ledger.contains(&office_id) || !perms.patient_view.contains(&office_id)
        {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(plan) = payment_plans::open_plan(db, &responsible_person_id)? else {
            continue;
        };
        let mut missed_cents = 0_i64;
        let mut missed_count = 0_i64;
        let mut earliest_missed: Option<NaiveDate> = None;
        for installment in &plan.installments {
            if installment.standing == InstallmentStanding::Missed {
                missed_cents += installment.amount_cents - installment.paid_cents;
                missed_count += 1;
                earliest_missed = Some(match earliest_missed {
                    Some(current) => current.min(installment.due_on),
                    None => installment.due_on,
                });
            }
        }
        let Some(earliest) = earliest_missed else {
            continue;
        };
        let overdue_days = (today - earliest).num_days().max(0);
        let Some(severity) = threshold.classify(overdue_days) else {
            continue;
        };
        let dollars = format!("${}.{:02}", missed_cents / 100, (missed_cents % 100).abs());
        out.push(ExceptionItem {
            kind: ExceptionKind::OverduePaymentPlans,
            severity,
            summary: format!(
                "{patient_name}: {missed_count} overdue payment plan installment(s) totaling {dollars} ({overdue_days}d)"
            ),
            target_kind: ExceptionTargetKind::PaymentPlan,
            target_id: plan.id,
            office_id: Some(office_id),
            patient_id: Some(patient_id),
            patient_name: Some(patient_name),
            chart_id: Some(chart_id),
            age_days: overdue_days,
            count: missed_count,
            allowed_actions: vec![ExceptionAction::OpenLedger],
        });
    }
    Ok(())
}

fn collect_integration_sync_failures(
    db: &Db,
    perms: &CallerPermissions,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    if !perms.setup_office {
        return Ok(());
    }
    let today = db.now_utc().date();
    let mut statement = db.conn().prepare(
        "SELECT i.id, i.name, i.status, i.last_failure_at, \
                (SELECT COUNT(*) FROM integration_sync_record r WHERE r.integration_id = i.id AND r.status = ?1), \
                (SELECT COUNT(*) FROM integration_sync_record r WHERE r.integration_id = i.id AND r.status = ?2), \
                (SELECT MIN(r.last_attempt_at) FROM integration_sync_record r WHERE r.integration_id = i.id AND r.status IN (?1, ?2)) \
         FROM integration i",
    )?;
    let rows = statement
        .query_map(
            params![
                SyncRecordStatus::Failed.as_str(),
                SyncRecordStatus::Pending.as_str(),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (
        integration_id,
        name,
        status_raw,
        last_failure_at,
        failed_count,
        pending_count,
        oldest_attempt,
    ) in rows
    {
        let is_failing = IntegrationStatus::parse(&status_raw) == Some(IntegrationStatus::Failing);
        if !is_failing && failed_count == 0 && pending_count == 0 {
            continue;
        }
        let anchor_day = last_failure_at
            .as_deref()
            .or(oldest_attempt.as_deref())
            .and_then(|text| text.get(..10))
            .and_then(parse_date)
            .unwrap_or(today);
        let age_days = (today - anchor_day).num_days().max(0);
        let severity = match threshold.classify(age_days) {
            Some(classified) => {
                if (is_failing || failed_count > 0) && classified < ExceptionSeverity::Important {
                    ExceptionSeverity::Important
                } else {
                    classified
                }
            }
            None if is_failing || failed_count > 0 => ExceptionSeverity::Important,
            None => continue,
        };
        let count = (failed_count + pending_count).max(1);
        let summary = if failed_count > 0 {
            format!("{name}: {failed_count} failed sync record(s)")
        } else if is_failing {
            format!("{name}: integration failing")
        } else {
            format!("{name}: {pending_count} stale pending sync record(s) ({age_days}d)")
        };
        out.push(ExceptionItem {
            kind: ExceptionKind::IntegrationSyncFailures,
            severity,
            summary,
            target_kind: ExceptionTargetKind::Integration,
            target_id: integration_id,
            office_id: None,
            patient_id: None,
            patient_name: None,
            chart_id: None,
            age_days,
            count,
            allowed_actions: vec![ExceptionAction::OpenIntegrations],
        });
    }

    let mut dlq_stmt = db.conn().prepare(
        "SELECT s.id, c.name, COUNT(*), MIN(d.updated_at) \
         FROM mcp_event_delivery d \
         JOIN mcp_event_subscription s ON s.id = d.subscription_id \
         JOIN api_client c ON c.id = s.api_client_id \
         WHERE d.delivery_state = ?1 \
         GROUP BY s.id, c.name \
         ORDER BY s.id",
    )?;
    let dlq_rows = dlq_stmt
        .query_map(
            [crate::mcp_delivery_lifecycle::McpDeliveryState::DeadLetter.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (sub_id, client_name, dead_count, oldest_at) in dlq_rows {
        let anchor_day = oldest_at
            .as_deref()
            .and_then(|text| text.get(..10))
            .and_then(parse_date)
            .unwrap_or(today);
        let age_days = (today - anchor_day).num_days().max(0);
        out.push(ExceptionItem {
            kind: ExceptionKind::IntegrationSyncFailures,
            severity: ExceptionSeverity::Urgent,
            summary: format!("{client_name}: {dead_count} dead-lettered MCP webhook event(s)"),
            target_kind: ExceptionTargetKind::Integration,
            target_id: sub_id,
            office_id: None,
            patient_id: None,
            patient_name: None,
            chart_id: None,
            age_days,
            count: dead_count,
            allowed_actions: vec![ExceptionAction::OpenIntegrations],
        });
    }

    let mut wf_stmt = db.conn().prepare(
        "SELECT wr.id, wr.name, COUNT(*), MIN(r.started_at) \
         FROM workflow_run r \
         JOIN workflow_rule wr ON wr.id = r.rule_id \
         WHERE r.status = ?1 \
         GROUP BY wr.id, wr.name \
         ORDER BY wr.id",
    )?;
    let wf_rows = wf_stmt
        .query_map(
            [prakari_rules::workflow_run_lifecycle::WorkflowRunState::Failed.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (rule_id, rule_name, fail_count, oldest_at) in wf_rows {
        let anchor_day = oldest_at
            .as_deref()
            .and_then(|text| text.get(..10))
            .and_then(parse_date)
            .unwrap_or(today);
        let age_days = (today - anchor_day).num_days().max(0);
        out.push(ExceptionItem {
            kind: ExceptionKind::IntegrationSyncFailures,
            severity: ExceptionSeverity::Urgent,
            summary: format!("Workflow rule '{rule_name}': {fail_count} failed run(s)"),
            target_kind: ExceptionTargetKind::Integration,
            target_id: rule_id,
            office_id: None,
            patient_id: None,
            patient_name: None,
            chart_id: None,
            age_days,
            count: fail_count,
            allowed_actions: vec![ExceptionAction::OpenIntegrations],
        });
    }
    Ok(())
}

fn collect_overdue_staff_tasks(
    db: &Db,
    perms: &CallerPermissions,
    today_by_office: &BTreeMap<String, NaiveDate>,
    threshold: ExceptionThreshold,
    out: &mut Vec<ExceptionItem>,
) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT t.id, t.office_id, t.patient_id, \
                CASE WHEN p.id IS NULL THEN NULL ELSE person.last_name || ', ' || person.first_name END, \
                (SELECT c.id FROM chart c WHERE c.patient_id = t.patient_id AND c.role = 'office' LIMIT 1), \
                t.title, t.priority, t.status, t.due_on, t.snoozed_until \
         FROM staff_task t \
         LEFT JOIN patient p ON p.id = t.patient_id \
         LEFT JOIN person ON person.id = p.person_id \
         WHERE t.status IN (?1, ?2)",
    )?;
    let rows = statement
        .query_map(
            params![TaskState::Open.as_str(), TaskState::Snoozed.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (
        task_id,
        office_id,
        patient_id,
        patient_name,
        chart_id,
        title,
        priority_raw,
        status_raw,
        due_on_raw,
        snoozed_until_raw,
    ) in rows
    {
        if !perms.schedule_view.contains(&office_id) {
            continue;
        }
        if patient_id.is_some() && !perms.patient_view.contains(&office_id) {
            continue;
        }
        let Some(&today) = today_by_office.get(&office_id) else {
            continue;
        };
        let Some(state) = TaskState::parse(&status_raw) else {
            continue;
        };
        let effective_due = match state {
            TaskState::Open => due_on_raw.as_deref().and_then(parse_date),
            TaskState::Snoozed => snoozed_until_raw
                .as_deref()
                .and_then(parse_date)
                .filter(|until| *until <= today),
            _ => None,
        };
        let Some(due_day) = effective_due else {
            continue;
        };
        let overdue_days = (today - due_day).num_days();
        if state == TaskState::Open && overdue_days <= 0 {
            continue;
        }
        let Some(classified) = threshold.classify(overdue_days.max(0)) else {
            continue;
        };
        let severity = if TaskPriority::parse(&priority_raw) == Some(TaskPriority::Urgent) {
            ExceptionSeverity::Urgent
        } else {
            classified
        };
        let mut actions = Vec::new();
        if perms.patient_edit.contains(&office_id)
            && task_lifecycle::allowed_actions(state).contains(&TaskAction::Complete)
        {
            actions.push(ExceptionAction::CompleteTask);
        }
        actions.push(ExceptionAction::OpenTasks);
        let due_text = date_text(due_day);
        let summary = match &patient_name {
            Some(name) => format!("{name}: {title} (due {due_text})"),
            None => format!("{title} (due {due_text})"),
        };
        out.push(ExceptionItem {
            kind: ExceptionKind::OverdueStaffTasks,
            severity,
            summary,
            target_kind: ExceptionTargetKind::StaffTask,
            target_id: task_id,
            office_id: Some(office_id),
            patient_id,
            patient_name,
            chart_id,
            age_days: overdue_days.max(0),
            count: 1,
            allowed_actions: actions,
        });
    }
    Ok(())
}
