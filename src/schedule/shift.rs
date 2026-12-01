use chrono::{Duration, NaiveDateTime};
use rusqlite::params;

use crate::availability::Segment;
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{
    SqlInstant, date_text, local_datetime_text, parse_instant, parse_local_datetime,
};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, LocalRange, LocalTimeError, OfficeLocal};
use crate::permissions::Permission;
use crate::visit_state::{VisitAction, visit_days};

use super::{
    AppointmentStatus, BookingError, Held, Placement, ReservationRole, ResourceSegment,
    StoredAppointment, command_ctx, command_offices, require_transition, reschedule,
    reservation_resource_name, stored_appointment, transition,
};

const SHIFT_PROVIDER_DAY: &str = "shift_provider_day";
const SCHEDULE_SHIFT_TABLE: &str = "schedule_shift";
const SHIFT_MIN_MINUTES: i64 = 5;
const SHIFT_MAX_MINUTES: i64 = 120;
const SHIFT_STEP_MINUTES: i64 = 5;
const ROLE_PATIENT: &str = "patient";

#[derive(Debug, Clone, Copy)]
pub struct ProviderShift<'a> {
    pub minutes: i64,
    pub until_local: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftedDay {
    pub shift_id: String,
    pub moved: Vec<String>,
}

#[derive(Debug)]
pub enum ShiftReason {
    Taken {
        resource_name: String,
        at_local: String,
    },
    PatientBusy {
        at_local: String,
    },
    Unavailable {
        resource_name: String,
        from_local: String,
        to_local: String,
    },
    AfterMidnight,
    Refused(Box<BookingError>),
}

struct ShiftWindow {
    on: String,
    from: String,
    until: Option<String>,
}

struct HeldSlot {
    role: ReservationRole,
    resource_id: String,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
}

struct ShiftedSlot {
    resource_id: String,
    segment: Segment,
    starts: OfficeLocal,
    ends: OfficeLocal,
}

impl ShiftedSlot {
    fn range(&self) -> LocalRange<'_> {
        LocalRange {
            starts_local: Some(&self.starts.text),
            ends_local: Some(&self.ends.text),
            start_utc_offset: Some(&self.starts.utc_offset),
            end_utc_offset: Some(&self.ends.utc_offset),
        }
    }

    fn segment_on(&self) -> ResourceSegment<'_> {
        ResourceSegment {
            resource_id: &self.resource_id,
            range: self.range(),
        }
    }
}

struct ShiftedVisit {
    visit: ShiftedSlot,
    operatory: Option<ShiftedSlot>,
    dentist: Option<ShiftedSlot>,
    hygienist: Option<ShiftedSlot>,
}

impl ShiftedVisit {
    fn placement(&self) -> Placement<'_> {
        Placement {
            visit: self.visit.range(),
            operatory: self.operatory.as_ref().map(ShiftedSlot::segment_on),
            dentist: self.dentist.as_ref().map(ShiftedSlot::segment_on),
            hygienist: self.hygienist.as_ref().map(ShiftedSlot::segment_on),
        }
    }

    fn slot_of(&self, role: ReservationRole) -> &ShiftedSlot {
        let held = match role {
            ReservationRole::Patient => None,
            ReservationRole::Operatory => self.operatory.as_ref(),
            ReservationRole::Dentist => self.dentist.as_ref(),
            ReservationRole::Hygienist => self.hygienist.as_ref(),
        };
        held.unwrap_or(&self.visit)
    }
}

pub fn shift_provider_day(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    shift: &ProviderShift,
) -> Result<ShiftedDay, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let shift_id = commands::run_refusable_at_offices(
        db,
        SHIFT_PROVIDER_DAY,
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| shift_day(db, request, appointment_id, shift, command_id),
    )?;
    Ok(shifted_day(db, shift_id)?)
}

fn shifted_day(db: &Db, shift_id: String) -> rusqlite::Result<ShiftedDay> {
    let mut statement = db.conn().prepare(
        "SELECT appointment_event.appointment_id FROM appointment_event \
         JOIN schedule_shift ON schedule_shift.command_id = appointment_event.command_id \
         WHERE schedule_shift.id = ?1 AND appointment_event.type = ?2 \
         ORDER BY appointment_event.new_starts_local, appointment_event.appointment_id",
    )?;
    let moved = statement
        .query_map(
            params![shift_id, VisitAction::Reschedule.stored_event()],
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ShiftedDay { shift_id, moved })
}

fn shift_day(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    shift: &ProviderShift,
    command_id: &str,
) -> Result<String, BookingError> {
    if !minutes_allowed(shift.minutes) {
        return Err(BookingError::ShiftMinutesInvalid);
    }
    let selected =
        stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    require_transition(db, &selected, VisitAction::Reschedule)?;
    if parse_local(&selected.starts_local)?.date()
        < local_time::local_today(db, &selected.office_id)?
    {
        return Err(BookingError::ShiftDayPast);
    }
    let provider_id =
        main_provider(db, appointment_id)?.ok_or(BookingError::AppointmentNotScheduled)?;
    let window = shift_window(&selected, shift)?;
    let shift_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO schedule_shift \
         (id, office_id, provider_id, on_date, from_local, until_local, minutes, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            shift_id,
            selected.office_id,
            provider_id,
            window.on,
            window.from,
            window.until,
            shift.minutes,
            command_id,
        ],
    )?;
    for target_id in shift_targets(db, &selected.office_id, &provider_id, &window)? {
        shift_visit(db, request, &target_id, shift.minutes, command_id)?;
    }
    commands::audit_success(
        db,
        request,
        SHIFT_PROVIDER_DAY,
        SCHEDULE_SHIFT_TABLE,
        &shift_id,
        None,
        command_id,
    )?;
    Ok(shift_id)
}

fn minutes_allowed(minutes: i64) -> bool {
    (SHIFT_MIN_MINUTES..=SHIFT_MAX_MINUTES).contains(&minutes) && minutes % SHIFT_STEP_MINUTES == 0
}

fn parse_local(text: &str) -> Result<NaiveDateTime, BookingError> {
    parse_local_datetime(text).ok_or_else(|| {
        BookingError::LocalTime(LocalTimeError::MalformedLocalTime(text.to_string()))
    })
}

fn shift_window(
    selected: &StoredAppointment,
    shift: &ProviderShift,
) -> Result<ShiftWindow, BookingError> {
    let from = parse_local(&selected.starts_local)?;
    let until = shift.until_local.map(parse_local).transpose()?;
    if until.is_some_and(|until| until <= from) {
        return Err(BookingError::InvalidSearch);
    }
    Ok(ShiftWindow {
        on: date_text(from.date()),
        from: local_datetime_text(from),
        until: until.map(local_datetime_text),
    })
}

fn main_provider(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare(
        "SELECT slot.provider_id FROM resource_reservation slot \
         JOIN resource_reservation visit \
           ON visit.appointment_id = slot.appointment_id AND visit.role = ?2 \
          AND visit.released_at IS NULL \
          AND visit.starts_at = slot.starts_at AND visit.ends_at = slot.ends_at \
         WHERE slot.appointment_id = ?1 AND slot.released_at IS NULL \
           AND slot.provider_id IS NOT NULL \
         ORDER BY slot.id LIMIT 1",
    )?;
    let mut rows = statement.query_map(params![appointment_id, ROLE_PATIENT], |row| row.get(0))?;
    rows.next().transpose()
}

fn shift_targets(
    db: &Db,
    office_id: &str,
    provider_id: &str,
    window: &ShiftWindow,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT appointment.id, appointment.starts_local FROM appointment \
         JOIN resource_reservation slot \
           ON slot.appointment_id = appointment.id AND slot.released_at IS NULL \
          AND slot.provider_id = ?2 \
         JOIN resource_reservation visit \
           ON visit.appointment_id = appointment.id AND visit.role = ?3 \
          AND visit.released_at IS NULL \
          AND visit.starts_at = slot.starts_at AND visit.ends_at = slot.ends_at \
         WHERE appointment.office_id = ?1 AND appointment.status = ?4 \
           AND substr(appointment.starts_local, 1, 10) = ?5 \
           AND appointment.starts_local >= ?6 \
           AND (?7 IS NULL OR appointment.starts_local < ?7) \
         ORDER BY appointment.starts_local DESC, appointment.id DESC",
    )?;
    statement
        .query_map(
            params![
                office_id,
                provider_id,
                ROLE_PATIENT,
                AppointmentStatus::Scheduled.as_str(),
                window.on,
                window.from,
                window.until,
            ],
            |row| row.get(0),
        )?
        .collect()
}

fn shift_visit(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    minutes: i64,
    command_id: &str,
) -> Result<(), BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    let ctx = command_ctx(db, &stored, VisitAction::Reschedule)?;
    if transition(stored.visit, VisitAction::Reschedule, ctx).is_err() {
        return Ok(());
    }
    let moved = shifted_visit(db, &stored, appointment_id, minutes)?;
    if leaves_its_day(&stored, &moved)? {
        return Err(blocked_visit(&stored, minutes, ShiftReason::AfterMidnight));
    }
    reschedule(
        db,
        request,
        appointment_id,
        &moved.placement(),
        None,
        command_id,
    )
    .map_err(|failure| blocked(db, &stored, minutes, &moved, failure))?;
    Ok(())
}

fn leaves_its_day(stored: &StoredAppointment, moved: &ShiftedVisit) -> Result<bool, BookingError> {
    let day = parse_local(&stored.starts_local)?.date();
    let days = visit_days(
        parse_local(&moved.visit.starts.text)?,
        parse_local(&moved.visit.ends.text)?,
    );
    Ok(days != (day, day))
}

fn shifted_visit(
    db: &Db,
    stored: &StoredAppointment,
    appointment_id: &str,
    minutes: i64,
) -> Result<ShiftedVisit, BookingError> {
    let mut visit = None;
    let mut operatory = None;
    let mut dentist = None;
    let mut hygienist = None;
    for held in held_slots(db, appointment_id)? {
        let slot = shifted_slot(db, &stored.office_id, &held, minutes)?;
        match held.role {
            ReservationRole::Patient => visit = Some(slot),
            ReservationRole::Operatory => operatory = Some(slot),
            ReservationRole::Dentist => dentist = Some(slot),
            ReservationRole::Hygienist => hygienist = Some(slot),
        }
    }
    Ok(ShiftedVisit {
        visit: visit.ok_or(BookingError::AppointmentNotScheduled)?,
        operatory,
        dentist,
        hygienist,
    })
}

fn held_slots(db: &Db, appointment_id: &str) -> Result<Vec<HeldSlot>, BookingError> {
    let mut statement = db.conn().prepare(
        "SELECT role, COALESCE(operatory_id, provider_id, patient_id), starts_at, ends_at \
         FROM resource_reservation WHERE appointment_id = ?1 AND released_at IS NULL \
         ORDER BY id",
    )?;
    let rows = statement
        .query_map(params![appointment_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, SqlInstant>(2)?.0,
                row.get::<_, SqlInstant>(3)?.0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(role, resource_id, starts_at, ends_at)| {
            Some(HeldSlot {
                role: ReservationRole::from_stored(&role)?,
                resource_id,
                starts_at,
                ends_at,
            })
        })
        .collect())
}

fn shifted_slot(
    db: &Db,
    office_id: &str,
    held: &HeldSlot,
    minutes: i64,
) -> Result<ShiftedSlot, BookingError> {
    let later = Duration::minutes(minutes);
    let (starts_at, ends_at) = (held.starts_at + later, held.ends_at + later);
    Ok(ShiftedSlot {
        resource_id: held.resource_id.clone(),
        segment: Segment { starts_at, ends_at },
        starts: local_time::office_local_at(db, office_id, starts_at)
            .map_err(BookingError::LocalTime)?,
        ends: local_time::office_local_at(db, office_id, ends_at)
            .map_err(BookingError::LocalTime)?,
    })
}

fn blocked(
    db: &Db,
    stored: &StoredAppointment,
    minutes: i64,
    moved: &ShiftedVisit,
    failure: BookingError,
) -> BookingError {
    match reason_for(db, &stored.office_id, moved, failure) {
        Ok(reason) => blocked_visit(stored, minutes, reason),
        Err(failure) => failure,
    }
}

fn blocked_visit(stored: &StoredAppointment, minutes: i64, reason: ShiftReason) -> BookingError {
    BookingError::ShiftBlocked {
        starts_local: stored.starts_local.clone(),
        minutes,
        reason,
    }
}

fn reason_for(
    db: &Db,
    office_id: &str,
    moved: &ShiftedVisit,
    failure: BookingError,
) -> Result<ShiftReason, BookingError> {
    match failure {
        BookingError::ResourceAlreadyReserved {
            role,
            resource_name,
            ..
        } => taken(db, office_id, role, moved.slot_of(role), resource_name),
        BookingError::NotAvailable { role } => unavailable(db, role, moved.slot_of(role)),
        BookingError::Database(failure) => Err(BookingError::Database(failure)),
        other => Ok(ShiftReason::Refused(Box::new(other))),
    }
}

fn held_by<'a>(role: ReservationRole, slot: &'a ShiftedSlot) -> Held<'a> {
    match role {
        ReservationRole::Operatory => Held::Operatory(&slot.resource_id),
        ReservationRole::Patient => Held::Patient(&slot.resource_id),
        ReservationRole::Dentist | ReservationRole::Hygienist => Held::Provider(&slot.resource_id),
    }
}

fn taken(
    db: &Db,
    office_id: &str,
    role: ReservationRole,
    slot: &ShiftedSlot,
    resource_name: String,
) -> Result<ShiftReason, BookingError> {
    let first =
        first_taken_at(db, held_by(role, slot), &slot.segment)?.unwrap_or(slot.segment.starts_at);
    let at_local =
        local_time::format_office_local(db, office_id, first).map_err(BookingError::LocalTime)?;
    Ok(match role {
        ReservationRole::Patient => ShiftReason::PatientBusy { at_local },
        _ => ShiftReason::Taken {
            resource_name,
            at_local,
        },
    })
}

fn unavailable(
    db: &Db,
    role: ReservationRole,
    slot: &ShiftedSlot,
) -> Result<ShiftReason, BookingError> {
    Ok(ShiftReason::Unavailable {
        resource_name: reservation_resource_name(db, held_by(role, slot))?,
        from_local: slot.starts.text.clone(),
        to_local: slot.ends.text.clone(),
    })
}

fn first_taken_at(
    db: &Db,
    held: Held,
    segment: &Segment,
) -> rusqlite::Result<Option<NaiveDateTime>> {
    let (operatory_id, provider_id, patient_id) = held.columns();
    let first: Option<String> = db.conn().query_row(
        "SELECT MIN(MAX(starts_at, ?1)) FROM resource_reservation \
         WHERE released_at IS NULL AND starts_at < ?2 AND ?1 < ends_at \
           AND (operatory_id = ?3 OR provider_id = ?4 OR patient_id = ?5)",
        params![
            SqlInstant(segment.starts_at),
            SqlInstant(segment.ends_at),
            operatory_id,
            provider_id,
            patient_id,
        ],
        |row| row.get(0),
    )?;
    Ok(first.as_deref().and_then(parse_instant))
}
