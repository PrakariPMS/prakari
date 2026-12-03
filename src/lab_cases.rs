use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::chart_events::{self, NewEvent, StreamType};
use crate::clinical::{
    ClinicalError, Reference, patient_of_chart, require_appointment_on_chart, require_reference,
    writable_chart,
};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::domain_events::{self, DomainEventType, NewDomainEvent};
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::plans;

const SEND_LAB_CASE: &str = "send_lab_case";
const ADVANCE_LAB_CASE: &str = "advance_lab_case";
const RECEIVE_LAB_CASE: &str = "receive_lab_case";
const RECORD_LAB_INVOICE: &str = "record_lab_invoice";
const CONVERT_LAB_CASE_TO_TRY_IN: &str = "convert_lab_case_to_try_in";
const RECORD_LAB_CASE_PATIENT_CONTACT: &str = "record_lab_case_patient_contact";
const LINK_LAB_CASE_VISIT: &str = "link_lab_case_visit";
const STORED_LAB_CASE: &str = "stored_lab_case";
const REPLAY_LAB_CASE: &str = "replay_lab_case";
const LAB_CASE_TABLE: &str = "lab_case";
const SCHEMA_VERSION: i64 = 2;
const EMPTY_PAYLOAD: &str = "{}";
const DENTIST_ROLE: &str = "dentist";
pub(crate) const INVOICED_EVENT: &str = "lab_case_invoiced";
pub(crate) const TRY_IN_EVENT: &str = "lab_case_converted_to_try_in";
pub(crate) const SEAT_LINKED_EVENT: &str = "lab_case_seat_linked";
pub(crate) use prakari_rules::lab_case_lifecycle::SENT_EVENT;
pub use prakari_rules::lab_case_lifecycle::{
    AT_LAB_STAGE, RECEIVED_STAGE, SENT_STAGE, SHIPPED_STAGE,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const EDIT_PATIENT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW_SCHEDULE: Access = Access {
    permission: Permission::ScheduleView,
    office_id: None,
};

pub use prakari_rules::lab_case_lifecycle::{
    LabCaseAction, LabCaseEvent, LabCaseRefusal, LabCaseState, VisitLabAction, allowed_actions,
    invoice_guard, link_visit_guard, patient_contact_guard, transition, try_in_guard,
    visit_lab_actions,
};

pub(crate) fn is_overdue(stage: &str, due_on: NaiveDate, today: NaiveDate) -> bool {
    LabCaseState::parse(stage).is_some_and(LabCaseState::is_out) && due_on <= today
}

impl From<LabCaseRefusal> for ClinicalError {
    fn from(refusal: LabCaseRefusal) -> Self {
        match refusal {
            LabCaseRefusal::NoLabCase => ClinicalError::NoLabCase,
            LabCaseRefusal::LabCaseAlreadyOut => ClinicalError::LabCaseAlreadyOut,
            LabCaseRefusal::LabCaseAlreadyBack => ClinicalError::LabCaseAlreadyBack,
            LabCaseRefusal::LabCaseAlreadyReached => ClinicalError::LabCaseAlreadyReached,
            LabCaseRefusal::VisitNotSeat => ClinicalError::LabCaseVisitNotSeat,
            LabCaseRefusal::VisitNotLinked => ClinicalError::LabCaseVisitNotLinked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabCaseContactOutcome {
    Told,
    LeftMessage,
    NoAnswer,
}

impl LabCaseContactOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Told => "told",
            Self::LeftMessage => "left_message",
            Self::NoAnswer => "no_answer",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "told" => Some(Self::Told),
            "left_message" => Some(Self::LeftMessage),
            "no_answer" => Some(Self::NoAnswer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabCaseAdvance {
    AtLab,
    Shipped,
}

impl LabCaseAdvance {
    pub fn event(self) -> LabCaseEvent {
        match self {
            Self::AtLab => LabCaseEvent::Acknowledge,
            Self::Shipped => LabCaseEvent::Ship,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpressionMethod {
    Impression,
    Scan,
}

impl ImpressionMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Impression => "impression",
            Self::Scan => "scan",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        [Self::Impression, Self::Scan]
            .into_iter()
            .find(|method| method.as_str() == stored)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabCaseProjection {
    pub id: String,
    pub chart_id: String,
    pub plan_item_ids: Vec<String>,
    pub lab_id: String,
    pub provider_id: String,
    pub appointment_id: Option<String>,
    pub try_in_appointment_id: Option<String>,
    pub material: String,
    pub shade: Option<String>,
    pub impression_on: NaiveDate,
    pub impression_method: ImpressionMethod,
    pub due_on: NaiveDate,
    pub stage: String,
    pub sent_on: NaiveDate,
    pub at_lab_on: Option<NaiveDate>,
    pub shipped_on: Option<NaiveDate>,
    pub received_on: Option<NaiveDate>,
    pub invoice_cents: Option<i64>,
    pub invoice_number: Option<String>,
    pub invoiced_on: Option<NaiveDate>,
    pub last_event_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewLabCase<'a> {
    pub plan_item_ids: &'a [String],
    pub lab_id: &'a str,
    pub provider_id: &'a str,
    pub material: &'a str,
    pub shade: Option<&'a str>,
    pub impression_on: NaiveDate,
    pub impression_method: ImpressionMethod,
    pub due_on: NaiveDate,
    pub appointment_id: Option<&'a str>,
}

pub fn send_lab_case(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case: &NewLabCase,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        SEND_LAB_CASE,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_send(db, request, chart_id, lab_case, command_id),
    )
}

pub fn advance_lab_case(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    stage: LabCaseAdvance,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        ADVANCE_LAB_CASE,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_advance(db, request, chart_id, lab_case_id, stage, command_id),
    )
}

pub fn receive_lab_case(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        RECEIVE_LAB_CASE,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_receive(db, request, chart_id, lab_case_id, command_id),
    )
}

pub fn record_lab_invoice(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    amount_cents: i64,
    invoice_number: Option<&str>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        RECORD_LAB_INVOICE,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| {
            write_invoice(
                db,
                request,
                chart_id,
                lab_case_id,
                amount_cents,
                invoice_number,
                command_id,
            )
        },
    )
}

pub fn convert_lab_case_to_try_in(
    db: &Db,
    request: &CommandRequest,
    lab_case_id: &str,
    appointment_id: &str,
) -> Result<String, CommandError> {
    let visit = appointment_office_and_patient(db, appointment_id)?;
    let offices = match &visit {
        Some((office_id, _)) => vec![office_id.clone()],
        None => all_office_ids(db)?,
    };
    let patient_id = match visit {
        Some((_, patient_id)) => Some(patient_id),
        None => patient_of_lab_case(db, lab_case_id)?,
    };
    commands::run_refusable_at_offices(
        db,
        CONVERT_LAB_CASE_TO_TRY_IN,
        request,
        Permission::ScheduleBook,
        &offices,
        patient_id.as_deref(),
        |db, command_id| write_try_in(db, request, lab_case_id, appointment_id, command_id),
    )
}

pub fn record_lab_case_patient_contact(
    db: &Db,
    request: &CommandRequest,
    lab_case_id: &str,
    appointment_id: &str,
    outcome: LabCaseContactOutcome,
) -> Result<String, CommandError> {
    let patient_id = patient_of_lab_case(db, lab_case_id)?;
    commands::run_refusable(
        db,
        RECORD_LAB_CASE_PATIENT_CONTACT,
        request,
        EDIT_PATIENT,
        patient_id.as_deref(),
        |db, command_id| {
            commands::require_permission(db, request.user_id, &VIEW_SCHEDULE)?;
            write_patient_contact(
                db,
                request,
                lab_case_id,
                appointment_id,
                outcome,
                command_id,
            )
        },
    )
}

pub fn link_lab_case_visit(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    appointment_id: Option<&str>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        LINK_LAB_CASE_VISIT,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| {
            write_link_visit(
                db,
                request,
                chart_id,
                lab_case_id,
                appointment_id,
                command_id,
            )
        },
    )
}

fn write_send(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case: &NewLabCase,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let items = distinct_items(lab_case.plan_item_ids);
    if items.is_empty() {
        return Err(ClinicalError::LabCaseNeedsItems);
    }
    for item in &items {
        require_item_on_chart(db, item, chart_id)?;
    }
    let (home_office_id, sent_on) = home_office_and_day(db, &owner.patient_id)?;
    require_reference(db, Reference::Lab, lab_case.lab_id)?;
    let (role, last_day) = provider_standing(db, lab_case.provider_id)?;
    if role.as_deref() != Some(DENTIST_ROLE) || last_day.is_some_and(|last| last.0 < sent_on) {
        return Err(ClinicalError::LabCaseNeedsDentist);
    }
    let material = lab_case.material.trim();
    if material.is_empty() {
        return Err(ClinicalError::LabCaseMaterialRequired);
    }
    if lab_case.impression_on > sent_on {
        return Err(ClinicalError::ImpressionAfterSend);
    }
    if lab_case.due_on < sent_on {
        return Err(ClinicalError::LabCaseDueBeforeSend);
    }
    if let Some(appointment_id) = lab_case.appointment_id {
        require_appointment_on_chart(db, appointment_id, chart_id)?;
    }
    for item in &items {
        require_item_open(db, item)?;
    }
    for item in &items {
        let status = chart_events::plan::item_row(db, item)?
            .ok_or(ClinicalError::UnknownPlanItem)?
            .item_status;
        if status != plans::PlanItemState::Accepted.as_str()
            && chart_events::plan::item_is_in_group(db, item)?
        {
            return Err(ClinicalError::LabCaseOptionNotChosen {
                item: crate::chart_summary::item_text(db, item, sent_on)?,
            });
        }
    }
    let remade = case_to_remake(db, &items)?;
    let items = remade
        .as_ref()
        .map_or(items, |case| case.plan_item_ids.clone());
    let lab_case_id = match remade {
        Some(existing) => existing.id,
        None => new_ulid(db)?,
    };
    let shade = lab_case
        .shade
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let payload: String = db.conn().query_row(
        "SELECT json_object('plan_item_ids', json(?1), 'lab_id', ?2, 'provider_id', ?3, \
                'appointment_id', ?4, 'material', ?5, 'shade', ?6, 'impression_on', ?7, \
                'impression_method', ?8, 'due_on', ?9)",
        params![
            json_array_text(db, &items)?,
            lab_case.lab_id,
            lab_case.provider_id,
            lab_case.appointment_id,
            material,
            shade,
            date_text(lab_case.impression_on),
            lab_case.impression_method.as_str(),
            date_text(lab_case.due_on),
        ],
        |row| row.get(0),
    )?;
    append(db, command_id, chart_id, &lab_case_id, SENT_EVENT, &payload)?;
    commands::audit_success(
        db,
        request,
        SEND_LAB_CASE,
        LAB_CASE_TABLE,
        &lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if is_overdue(LabCaseState::Sent.as_str(), lab_case.due_on, sent_on) {
        domain_events::append_domain_event(
            db,
            command_id,
            &NewDomainEvent {
                event_type: DomainEventType::LabCaseOverdue,
                entity_kind: LAB_CASE_TABLE,
                entity_id: &lab_case_id,
                office_id: Some(&home_office_id),
                patient_id: Some(&owner.patient_id),
                payload_json: serde_json::json!({
                    "chart_id": chart_id,
                    "due_on": date_text(lab_case.due_on),
                    "stage": LabCaseState::Sent.as_str(),
                })
                .to_string(),
            },
        )?;
    }
    Ok(lab_case_id)
}

fn distinct_items(plan_item_ids: &[String]) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    for item in plan_item_ids {
        if !items.contains(item) {
            items.push(item.clone());
        }
    }
    items
}

fn json_array_text(db: &Db, items: &[String]) -> rusqlite::Result<String> {
    let placeholders = vec!["?"; items.len()].join(", ");
    db.conn().query_row(
        &format!("SELECT json_array({placeholders})"),
        params_from_iter(items),
        |row| row.get(0),
    )
}

fn require_item_on_chart(db: &Db, plan_item_id: &str, chart_id: &str) -> Result<(), ClinicalError> {
    let item_chart =
        plans::plan_item_chart(db, plan_item_id)?.ok_or(ClinicalError::UnknownPlanItem)?;
    if item_chart == chart_id {
        Ok(())
    } else {
        Err(ClinicalError::PlanItemNotOnChart)
    }
}

fn require_item_open(db: &Db, plan_item_id: &str) -> Result<(), ClinicalError> {
    if chart_events::procedure::plan_item_has_live_procedure(db, plan_item_id)? {
        return Err(ClinicalError::PlanItemAlreadyCompleted);
    }
    let item =
        chart_events::plan::item_row(db, plan_item_id)?.ok_or(ClinicalError::UnknownPlanItem)?;
    if item.item_status == plans::PlanItemState::Declined.as_str() {
        return Err(ClinicalError::PlanItemDeclined);
    }
    Ok(())
}

fn home_office_and_day(db: &Db, patient_id: &str) -> Result<(String, NaiveDate), ClinicalError> {
    let office_id: String = db.conn().query_row(
        "SELECT home_office_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let today = local_time::local_date_at(db, &office_id, db.now_utc())?;
    Ok((office_id, today))
}

fn provider_standing(
    db: &Db,
    provider_id: &str,
) -> Result<(Option<String>, Option<SqlDate>), ClinicalError> {
    db.conn()
        .query_row(
            "SELECT provider_role, terminated_on FROM provider WHERE id = ?1",
            [provider_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownReference(Reference::Provider))
}

fn case_to_remake(db: &Db, items: &[String]) -> Result<Option<LabCaseProjection>, ClinicalError> {
    let mut holding: Vec<LabCaseProjection> = Vec::new();
    for item in items {
        let Some(case) = load_by_plan_item(db, item)? else {
            continue;
        };
        if holding.iter().all(|held| held.id != case.id) {
            holding.push(case);
        }
    }
    for case in &holding {
        transition(Some(read_state(case)?), LabCaseEvent::Send)?;
    }
    match holding.pop() {
        None => Ok(None),
        Some(case) if holding.is_empty() && same_items(&case.plan_item_ids, items) => {
            Ok(Some(case))
        }
        Some(_) => Err(ClinicalError::LabCaseRemakeNeedsSameItems),
    }
}

fn same_items(case_items: &[String], items: &[String]) -> bool {
    case_items.len() == items.len() && items.iter().all(|item| case_items.contains(item))
}

fn write_advance(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    stage: LabCaseAdvance,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    write_stage_event(
        db,
        request,
        chart_id,
        lab_case_id,
        ADVANCE_LAB_CASE,
        stage.event(),
        command_id,
    )
}

fn write_receive(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    write_stage_event(
        db,
        request,
        chart_id,
        lab_case_id,
        RECEIVE_LAB_CASE,
        LabCaseEvent::Receive,
        command_id,
    )
}

fn write_stage_event(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    operation: &str,
    event: LabCaseEvent,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let existing = load_lab_case(db, lab_case_id)?.filter(|case| case.chart_id == chart_id);
    let state = existing.as_ref().map(read_state).transpose()?;
    let next_state = transition(state, event)?;
    append(
        db,
        command_id,
        chart_id,
        lab_case_id,
        event.as_str(),
        EMPTY_PAYLOAD,
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        LAB_CASE_TABLE,
        lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if let Some(case) = existing.as_ref()
        && matches!(event, LabCaseEvent::Acknowledge | LabCaseEvent::Ship)
    {
        let (home_office_id, today) = home_office_and_day(db, &owner.patient_id)?;
        if is_overdue(next_state.as_str(), case.due_on, today) {
            domain_events::append_domain_event(
                db,
                command_id,
                &NewDomainEvent {
                    event_type: DomainEventType::LabCaseOverdue,
                    entity_kind: LAB_CASE_TABLE,
                    entity_id: lab_case_id,
                    office_id: Some(&home_office_id),
                    patient_id: Some(&owner.patient_id),
                    payload_json: serde_json::json!({
                        "chart_id": chart_id,
                        "due_on": date_text(case.due_on),
                        "stage": next_state.as_str(),
                    })
                    .to_string(),
                },
            )?;
        }
    }
    Ok(lab_case_id.to_string())
}

fn write_invoice(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    amount_cents: i64,
    invoice_number: Option<&str>,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let existing = load_lab_case(db, lab_case_id)?.filter(|case| case.chart_id == chart_id);
    let state = existing.as_ref().map(read_state).transpose()?;
    invoice_guard(state).map_err(|_| ClinicalError::UnknownLabCase)?;
    if amount_cents < 0 {
        return Err(ClinicalError::LabCaseInvoiceNegative);
    }
    let number = invoice_number
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let payload: String = db.conn().query_row(
        "SELECT json_object('amount_cents', ?1, 'invoice_number', ?2)",
        params![amount_cents, number],
        |row| row.get(0),
    )?;
    append(
        db,
        command_id,
        chart_id,
        lab_case_id,
        INVOICED_EVENT,
        &payload,
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_LAB_INVOICE,
        LAB_CASE_TABLE,
        lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(lab_case_id.to_string())
}

fn write_try_in(
    db: &Db,
    request: &CommandRequest,
    lab_case_id: &str,
    appointment_id: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let existing = load_lab_case(db, lab_case_id)?.ok_or(ClinicalError::UnknownLabCase)?;
    let owner = writable_chart(db, &existing.chart_id)?;
    let is_seat = existing.appointment_id.as_deref() == Some(appointment_id);
    try_in_guard(Some(read_state(&existing)?), is_seat)?;
    let payload: String = db.conn().query_row(
        "SELECT json_object('appointment_id', ?1)",
        params![appointment_id],
        |row| row.get(0),
    )?;
    append(
        db,
        command_id,
        &existing.chart_id,
        lab_case_id,
        TRY_IN_EVENT,
        &payload,
    )?;
    commands::audit_success(
        db,
        request,
        CONVERT_LAB_CASE_TO_TRY_IN,
        LAB_CASE_TABLE,
        lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(lab_case_id.to_string())
}

fn write_patient_contact(
    db: &Db,
    request: &CommandRequest,
    lab_case_id: &str,
    appointment_id: &str,
    outcome: LabCaseContactOutcome,
    command_id: &Command,
) -> Result<String, CommandError> {
    let existing = load_lab_case(db, lab_case_id)?.ok_or(ClinicalError::UnknownLabCase)?;
    let owner = writable_chart(db, &existing.chart_id)?;
    let is_linked = existing.appointment_id.as_deref() == Some(appointment_id)
        || existing.try_in_appointment_id.as_deref() == Some(appointment_id);
    patient_contact_guard(Some(read_state(&existing)?), is_linked).map_err(ClinicalError::from)?;
    let (_, contacted_on) = home_office_and_day(db, &owner.patient_id)?;
    let contact_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO lab_case_contact \
         (id, position, lab_case_id, appointment_id, outcome, contacted_on, contacted_at, \
          contacted_by, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM lab_case_contact), \
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            contact_id,
            lab_case_id,
            appointment_id,
            outcome.as_str(),
            SqlDate(contacted_on),
            SqlInstant(db.now_utc()),
            request.user_id,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_LAB_CASE_PATIENT_CONTACT,
        LAB_CASE_TABLE,
        lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(contact_id)
}

fn write_link_visit(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    lab_case_id: &str,
    appointment_id: Option<&str>,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let existing = load_lab_case(db, lab_case_id)?.filter(|case| case.chart_id == chart_id);
    let state = existing.as_ref().map(read_state).transpose()?;
    link_visit_guard(state).map_err(|_| ClinicalError::UnknownLabCase)?;
    let existing = existing.ok_or(ClinicalError::UnknownLabCase)?;
    if let Some(appointment_id) = appointment_id {
        require_appointment_on_chart(db, appointment_id, chart_id)?;
        if existing.try_in_appointment_id.as_deref() == Some(appointment_id) {
            return Err(ClinicalError::LabCaseVisitIsTryIn);
        }
    }
    let payload: String = db.conn().query_row(
        "SELECT json_object('appointment_id', ?1)",
        params![appointment_id],
        |row| row.get(0),
    )?;
    append(
        db,
        command_id,
        chart_id,
        lab_case_id,
        SEAT_LINKED_EVENT,
        &payload,
    )?;
    commands::audit_success(
        db,
        request,
        LINK_LAB_CASE_VISIT,
        LAB_CASE_TABLE,
        lab_case_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(lab_case_id.to_string())
}

fn appointment_office_and_patient(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT appointment.office_id, chart.patient_id \
             FROM appointment \
             JOIN chart ON chart.id = appointment.chart_id \
             WHERE appointment.id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn patient_of_lab_case(db: &Db, lab_case_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart.patient_id \
             FROM lab_case \
             JOIN chart ON chart.id = lab_case.chart_id \
             WHERE lab_case.id = ?1",
            [lab_case_id],
            |row| row.get(0),
        )
        .optional()
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()
}

fn append(
    db: &Db,
    command_id: &Command,
    chart_id: &str,
    lab_case_id: &str,
    event_type: &str,
    payload: &str,
) -> rusqlite::Result<String> {
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id,
            stream_type: StreamType::LabCase,
            stream_id: lab_case_id,
            event_type,
            schema_version: SCHEMA_VERSION,
            payload,
        },
    )
}

pub(crate) fn read_state(lab_case: &LabCaseProjection) -> rusqlite::Result<LabCaseState> {
    LabCaseState::parse(&lab_case.stage).ok_or(rusqlite::Error::InvalidQuery)
}

const LAB_CASE_COLUMNS: &str = "id, chart_id, lab_id, provider_id, appointment_id, \
     try_in_appointment_id, material, shade, impression_on, impression_method, due_on, stage, \
     sent_on, at_lab_on, shipped_on, received_on, invoice_cents, invoice_number, invoiced_on, \
     last_event_id";

fn projection_of(db: &Db, row: &rusqlite::Row) -> rusqlite::Result<LabCaseProjection> {
    let id: String = row.get(0)?;
    let method: String = row.get(9)?;
    Ok(LabCaseProjection {
        plan_item_ids: plan_item_ids_of(db, &id)?,
        id,
        chart_id: row.get(1)?,
        lab_id: row.get(2)?,
        provider_id: row.get(3)?,
        appointment_id: row.get(4)?,
        try_in_appointment_id: row.get(5)?,
        material: row.get(6)?,
        shade: row.get(7)?,
        impression_on: row.get::<_, SqlDate>(8)?.0,
        impression_method: ImpressionMethod::parse(&method).ok_or(rusqlite::Error::InvalidQuery)?,
        due_on: row.get::<_, SqlDate>(10)?.0,
        stage: row.get(11)?,
        sent_on: row.get::<_, SqlDate>(12)?.0,
        at_lab_on: row.get::<_, Option<SqlDate>>(13)?.map(|date| date.0),
        shipped_on: row.get::<_, Option<SqlDate>>(14)?.map(|date| date.0),
        received_on: row.get::<_, Option<SqlDate>>(15)?.map(|date| date.0),
        invoice_cents: row.get(16)?,
        invoice_number: row.get(17)?,
        invoiced_on: row.get::<_, Option<SqlDate>>(18)?.map(|date| date.0),
        last_event_id: row.get(19)?,
    })
}

fn plan_item_ids_of(db: &Db, lab_case_id: &str) -> rusqlite::Result<Vec<String>> {
    db.conn()
        .prepare("SELECT plan_item_id FROM lab_case_item WHERE lab_case_id = ?1 ORDER BY position")?
        .query_map([lab_case_id], |row| row.get(0))?
        .collect()
}

pub(crate) fn load_lab_case(
    db: &Db,
    lab_case_id: &str,
) -> rusqlite::Result<Option<LabCaseProjection>> {
    db.conn()
        .query_row(
            &format!("SELECT {LAB_CASE_COLUMNS} FROM lab_case WHERE id = ?1"),
            [lab_case_id],
            |row| projection_of(db, row),
        )
        .optional()
}

fn load_by_plan_item(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<LabCaseProjection>> {
    let lab_case_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT lab_case_id FROM lab_case_item WHERE plan_item_id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .optional()?;
    lab_case_id.map_or(Ok(None), |id| load_lab_case(db, &id))
}

fn lab_case_target(lab_case_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: LAB_CASE_TABLE,
        id: lab_case_id,
    }
}

pub fn stored_lab_case(
    db: &Db,
    reader: &Reader,
    lab_case_id: &str,
) -> Result<Option<LabCaseProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_LAB_CASE,
        VIEW_CHART,
        lab_case_target(lab_case_id),
        |db| load_lab_case(db, lab_case_id),
    )
}

pub fn replay_lab_case(
    db: &Db,
    reader: &Reader,
    lab_case_id: &str,
) -> Result<Option<LabCaseProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_LAB_CASE,
        VIEW_CHART,
        lab_case_target(lab_case_id),
        |db| chart_events::lab_case::replay(db, lab_case_id),
    )
}

pub fn lab_case_chart(db: &Db, lab_case_id: &str) -> rusqlite::Result<Option<String>> {
    Ok(load_lab_case(db, lab_case_id)?.map(|case| case.chart_id))
}

pub fn plan_item_chart(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<String>> {
    plans::plan_item_chart(db, plan_item_id)
}
