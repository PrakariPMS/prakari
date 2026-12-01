use chrono::NaiveDate;
use chrono::NaiveDateTime;
use rusqlite::params;

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, date_text, parse_local_datetime};
use crate::db::Db;
use crate::local_time;
use crate::organization::SetupError;
use crate::patients::display_name;
use crate::permissions::{Access, Permission};
use crate::schedule::UNDONE_EVENT;
use crate::visit_state::{AppointmentStatus, FLOW_NONE, VisitAction};

const CLOSE_OFFICE_DAY: &str = "close_office_day";
const CLOSURE_PREVIEW: &str = "closure_preview";
const OFFICE_TABLE: &str = "office";
const APPOINTMENT_TABLE: &str = "appointment";
const VISIT_DATE: &str = "substr(appointment.starts_local, 1, 10)";

fn standing_shift_sql() -> String {
    let rescheduled = VisitAction::Reschedule.stored_event();
    let confirmed = VisitAction::Confirm.stored_event();
    let not_undone = |event: &str| {
        format!(
            "NOT EXISTS (SELECT 1 FROM appointment_event undone \
             WHERE undone.type = '{UNDONE_EVENT}' AND undone.undoes_event_id = {event}.id)"
        )
    };
    let known_until = format!(
        "COALESCE((SELECT MAX(edge.position) FROM appointment_event edge \
                   WHERE edge.appointment_id = standing.appointment_id \
                     AND edge.position < standing.position \
                     AND (edge.type = '{confirmed}' \
                          OR (edge.type = '{rescheduled}' AND NOT EXISTS ( \
                                SELECT 1 FROM schedule_shift by_hand \
                                WHERE by_hand.command_id = edge.command_id))) \
                     AND {edge_not_undone}), 0)",
        edge_not_undone = not_undone("edge"),
    );
    let run = format!(
        "FROM appointment_event run \
         JOIN schedule_shift run_shift ON run_shift.command_id = run.command_id \
         WHERE run.appointment_id = standing.appointment_id AND run.type = '{rescheduled}' \
           AND run.position > {known_until} AND run.position <= standing.position \
           AND {run_not_undone}",
        run_not_undone = not_undone("run"),
    );
    format!(
        "SELECT standing.appointment_id AS appointment_id, \
                (SELECT SUM(run_shift.minutes) {run}) AS minutes, \
                (SELECT run.prev_starts_local {run} ORDER BY run.position LIMIT 1) AS was_local \
         FROM appointment_event standing \
         JOIN schedule_shift ON schedule_shift.command_id = standing.command_id \
         WHERE standing.type = '{rescheduled}' AND {standing_not_undone} \
           AND NOT EXISTS (SELECT 1 FROM appointment_event later \
                           WHERE later.appointment_id = standing.appointment_id \
                             AND later.type = '{rescheduled}' AND later.position > standing.position \
                             AND {later_not_undone}) \
           AND NOT EXISTS (SELECT 1 FROM appointment_event confirmed \
                           WHERE confirmed.appointment_id = standing.appointment_id \
                             AND confirmed.type = '{confirmed}' \
                             AND confirmed.position > standing.position \
                             AND {confirmed_not_undone})",
        standing_not_undone = not_undone("standing"),
        later_not_undone = not_undone("later"),
        confirmed_not_undone = not_undone("confirmed"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookedVisit {
    pub appointment_id: String,
    pub office_id: String,
    pub patient_id: String,
    pub person_id: String,
    pub home_office_id: String,
    pub patient_name: String,
    pub birth_date: Option<NaiveDate>,
    pub mobile_phone: Option<String>,
    pub starts_local: NaiveDateTime,
    pub ends_local: NaiveDateTime,
    pub appointment_type: Option<String>,
    pub closure_name: Option<String>,
    pub moved_minutes: Option<i64>,
    pub was_starts_local: Option<NaiveDateTime>,
}

pub fn close_office_day(
    db: &Db,
    request: &CommandRequest,
    office_id: &str,
    on_date: NaiveDate,
    name: &str,
) -> Result<String, CommandError> {
    let access = Access {
        permission: Permission::SetupCatalog,
        office_id: Some(office_id),
    };
    commands::run_refusable(
        db,
        CLOSE_OFFICE_DAY,
        request,
        access,
        None,
        |db, command| -> Result<String, CommandError> {
            let trimmed_name = name.trim();
            if trimmed_name.is_empty() {
                return Err(SetupError::ClosureNeedsName.into());
            }
            if on_date < local_time::local_today(db, office_id)? {
                return Err(SetupError::ClosureInPast.into());
            }
            let on_text = date_text(on_date);
            let inserted = db.conn().execute(
                "INSERT INTO office_closure (office_id, on_date, name, command_id) \
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT (office_id, on_date) DO NOTHING",
                params![office_id, &on_text, trimmed_name, command.id()],
            )?;
            if inserted == 0 {
                return Err(SetupError::ClosureExists.into());
            }
            commands::audit_success(
                db,
                request,
                CLOSE_OFFICE_DAY,
                OFFICE_TABLE,
                office_id,
                None,
                command,
            )?;
            Ok(on_text)
        },
    )
}

pub fn closure_preview(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    on_date: NaiveDate,
) -> Result<Vec<BookedVisit>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        CLOSURE_PREVIEW,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
    )?;
    db.in_transaction(|db| {
        local_time::building_zone(db, office_id)?;
        let visits = booked_visits(
            db,
            &format!("AND appointment.office_id = ?3 AND {VISIT_DATE} = ?4"),
            params![
                AppointmentStatus::Scheduled.as_str(),
                FLOW_NONE,
                office_id,
                date_text(on_date)
            ],
        )?;
        for visit in &visits {
            commands::audit_read_once(
                db,
                reader.user_id,
                CLOSURE_PREVIEW,
                APPOINTMENT_TABLE,
                &visit.appointment_id,
                &visit.patient_id,
            )?;
        }
        Ok::<_, CommandError>(visits)
    })
}

pub(crate) fn booked_visits_to_call(db: &Db) -> rusqlite::Result<Vec<BookedVisit>> {
    booked_visits(
        db,
        "AND (office_closure.name IS NOT NULL OR shift.minutes IS NOT NULL)",
        params![AppointmentStatus::Scheduled.as_str(), FLOW_NONE],
    )
}

fn booked_visits(
    db: &Db,
    narrowing: &str,
    values: impl rusqlite::Params,
) -> rusqlite::Result<Vec<BookedVisit>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT appointment.id, appointment.office_id, chart.patient_id, patient.person_id, \
                patient.home_office_id, person.first_name, person.last_name, person.birth_date, \
                person.mobile_phone, appointment.starts_local, appointment.ends_local, \
                appointment_type.name, office_closure.name, shift.minutes, shift.was_local \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
         LEFT JOIN office_closure ON office_closure.office_id = appointment.office_id \
              AND office_closure.on_date = {VISIT_DATE} \
         LEFT JOIN ({standing_shift}) shift ON shift.appointment_id = appointment.id \
         WHERE appointment.status = ?1 AND appointment.flow = ?2 \
           AND person.deceased_on IS NULL \
           AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                           WHERE replacement.replaces_appointment_id = appointment.id) \
           {narrowing} \
         ORDER BY appointment.starts_local, appointment.id",
        standing_shift = standing_shift_sql(),
    ))?;
    let rows = statement.query_map(values, |row| {
        Ok(BookedVisit {
            appointment_id: row.get(0)?,
            office_id: row.get(1)?,
            patient_id: row.get(2)?,
            person_id: row.get(3)?,
            home_office_id: row.get(4)?,
            patient_name: display_name(&row.get::<_, String>(5)?, &row.get::<_, String>(6)?),
            birth_date: row.get::<_, Option<SqlDate>>(7)?.map(|date| date.0),
            mobile_phone: row.get(8)?,
            starts_local: local_datetime(row.get(9)?, 9)?,
            ends_local: local_datetime(row.get(10)?, 10)?,
            appointment_type: row.get(11)?,
            closure_name: row.get(12)?,
            moved_minutes: row.get(13)?,
            was_starts_local: row
                .get::<_, Option<String>>(14)?
                .map(|text| local_datetime(text, 14))
                .transpose()?,
        })
    })?;
    rows.collect()
}

fn local_datetime(text: String, column: usize) -> rusqlite::Result<NaiveDateTime> {
    parse_local_datetime(&text).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(
            column,
            "local datetime".into(),
            rusqlite::types::Type::Text,
        )
    })
}
