use chrono::NaiveDate;
use rusqlite::params;

use crate::chart_events::{StoredEvent, StreamType, read_stream};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::lab_cases::{
    INVOICED_EVENT, ImpressionMethod, LabCaseEvent, LabCaseProjection, LabCaseRefusal,
    LabCaseState, SEAT_LINKED_EVENT, TRY_IN_EVENT, load_lab_case, read_state, transition,
};
use crate::local_time;

pub(crate) fn replay(db: &Db, lab_case_id: &str) -> rusqlite::Result<Option<LabCaseProjection>> {
    read_stream(db, StreamType::LabCase, lab_case_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, lab_case_id, projection, event)
        })
}

pub(super) fn project(db: &Db, lab_case_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let earlier = load_lab_case(db, lab_case_id)?;
    match apply(db, lab_case_id, earlier, event)? {
        Some(next) => write_row(db, &next),
        None => Ok(()),
    }
}

fn apply(
    db: &Db,
    lab_case_id: &str,
    previous: Option<LabCaseProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<LabCaseProjection>> {
    if event.event_type == INVOICED_EVENT {
        return invoiced(db, previous, event).map(Some);
    }
    if event.event_type == TRY_IN_EVENT {
        return converted_to_try_in(db, previous, event).map(Some);
    }
    if event.event_type == SEAT_LINKED_EVENT {
        return seat_linked(db, previous, event).map(Some);
    }
    let lab_event = LabCaseEvent::parse(&event.event_type)
        .ok_or_else(|| lifecycle_error(UnknownLabCaseEvent))?;
    let state = previous.as_ref().map(read_state).transpose()?;
    let next_state = transition(state, lab_event).map_err(lifecycle_error)?;
    let day = office_day(db, event)?;
    if lab_event == LabCaseEvent::Send {
        return sent(db, lab_case_id, previous, next_state, day, event).map(Some);
    }
    let earlier = previous.ok_or_else(|| lifecycle_error(LabCaseRefusal::NoLabCase))?;
    let reached = |stage: LabCaseState, stamped: Option<NaiveDate>| {
        if next_state == stage {
            Some(day)
        } else {
            stamped
        }
    };
    Ok(Some(LabCaseProjection {
        stage: next_state.as_str().to_string(),
        at_lab_on: reached(LabCaseState::AtLab, earlier.at_lab_on),
        shipped_on: reached(LabCaseState::Shipped, earlier.shipped_on),
        received_on: reached(LabCaseState::Received, earlier.received_on),
        last_event_id: event.id.clone(),
        ..earlier
    }))
}

fn invoiced(
    db: &Db,
    previous: Option<LabCaseProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<LabCaseProjection> {
    let earlier = previous.ok_or_else(|| lifecycle_error(LabCaseRefusal::NoLabCase))?;
    let day = office_day(db, event)?;
    let (amount_cents, invoice_number): (i64, Option<String>) = db.conn().query_row(
        "SELECT json_extract(?1, '$.amount_cents'), json_extract(?1, '$.invoice_number')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(LabCaseProjection {
        invoice_cents: Some(amount_cents),
        invoice_number,
        invoiced_on: Some(day),
        last_event_id: event.id.clone(),
        ..earlier
    })
}

fn converted_to_try_in(
    db: &Db,
    previous: Option<LabCaseProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<LabCaseProjection> {
    let earlier = previous.ok_or_else(|| lifecycle_error(LabCaseRefusal::NoLabCase))?;
    let appointment_id: String = db.conn().query_row(
        "SELECT json_extract(?1, '$.appointment_id')",
        [&event.payload],
        |row| row.get(0),
    )?;
    Ok(LabCaseProjection {
        appointment_id: None,
        try_in_appointment_id: Some(appointment_id),
        last_event_id: event.id.clone(),
        ..earlier
    })
}

fn seat_linked(
    db: &Db,
    previous: Option<LabCaseProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<LabCaseProjection> {
    let earlier = previous.ok_or_else(|| lifecycle_error(LabCaseRefusal::NoLabCase))?;
    let appointment_id: Option<String> = db.conn().query_row(
        "SELECT json_extract(?1, '$.appointment_id')",
        [&event.payload],
        |row| row.get(0),
    )?;
    Ok(LabCaseProjection {
        appointment_id,
        last_event_id: event.id.clone(),
        ..earlier
    })
}

fn sent(
    db: &Db,
    lab_case_id: &str,
    previous: Option<LabCaseProjection>,
    state: LabCaseState,
    day: NaiveDate,
    event: &StoredEvent,
) -> rusqlite::Result<LabCaseProjection> {
    let (invoice_cents, invoice_number, invoiced_on) = previous
        .map_or((None, None, None), |case| {
            (case.invoice_cents, case.invoice_number, case.invoiced_on)
        });
    db.conn().query_row(
        "SELECT json_extract(?1, '$.lab_id'), json_extract(?1, '$.provider_id'), \
                json_extract(?1, '$.appointment_id'), json_extract(?1, '$.material'), \
                json_extract(?1, '$.shade'), json_extract(?1, '$.impression_on'), \
                json_extract(?1, '$.impression_method'), json_extract(?1, '$.due_on')",
        [&event.payload],
        |row| {
            let method: String = row.get(6)?;
            Ok(LabCaseProjection {
                id: lab_case_id.to_string(),
                chart_id: event.chart_id.clone(),
                plan_item_ids: payload_items(db, &event.payload)?,
                lab_id: row.get(0)?,
                provider_id: row.get(1)?,
                appointment_id: row.get(2)?,
                try_in_appointment_id: None,
                material: row.get(3)?,
                shade: row.get(4)?,
                impression_on: row.get::<_, SqlDate>(5)?.0,
                impression_method: ImpressionMethod::parse(&method)
                    .ok_or(rusqlite::Error::InvalidQuery)?,
                due_on: row.get::<_, SqlDate>(7)?.0,
                stage: state.as_str().to_string(),
                sent_on: day,
                at_lab_on: None,
                shipped_on: None,
                received_on: None,
                invoice_cents,
                invoice_number: invoice_number.clone(),
                invoiced_on,
                last_event_id: event.id.clone(),
            })
        },
    )
}

fn payload_items(_db: &Db, payload: &str) -> rusqlite::Result<Vec<String>> {
    let value: serde_json::Value = crate::db::from_json(payload)?;
    match value.get("plan_item_ids") {
        Some(items) => serde_json::from_value(items.clone()).map_err(|failure| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(failure),
            )
        }),
        None => Ok(Vec::new()),
    }
}

fn office_day(db: &Db, event: &StoredEvent) -> rusqlite::Result<NaiveDate> {
    let (office_id, recorded_at): (String, SqlInstant) = db.conn().query_row(
        "SELECT patient.home_office_id, event.recorded_at FROM chart_event event \
         JOIN chart ON chart.id = event.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         WHERE event.id = ?1",
        [&event.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(local_time::local_date_at(db, &office_id, recorded_at.0)?)
}

fn write_row(db: &Db, lab_case: &LabCaseProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO lab_case \
         (id, chart_id, lab_id, provider_id, appointment_id, try_in_appointment_id, material, \
          shade, impression_on, impression_method, due_on, stage, sent_on, at_lab_on, shipped_on, \
          received_on, invoice_cents, invoice_number, invoiced_on, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20) \
         ON CONFLICT (id) DO UPDATE SET \
           lab_id = excluded.lab_id, provider_id = excluded.provider_id, \
           appointment_id = excluded.appointment_id, \
           try_in_appointment_id = excluded.try_in_appointment_id, \
           material = excluded.material, shade = excluded.shade, \
           impression_on = excluded.impression_on, impression_method = excluded.impression_method, \
           due_on = excluded.due_on, stage = excluded.stage, sent_on = excluded.sent_on, \
           at_lab_on = excluded.at_lab_on, shipped_on = excluded.shipped_on, \
           received_on = excluded.received_on, invoice_cents = excluded.invoice_cents, \
           invoice_number = excluded.invoice_number, invoiced_on = excluded.invoiced_on, \
           last_event_id = excluded.last_event_id",
        params![
            lab_case.id,
            lab_case.chart_id,
            lab_case.lab_id,
            lab_case.provider_id,
            lab_case.appointment_id,
            lab_case.try_in_appointment_id,
            lab_case.material,
            lab_case.shade,
            SqlDate(lab_case.impression_on),
            lab_case.impression_method.as_str(),
            SqlDate(lab_case.due_on),
            lab_case.stage,
            SqlDate(lab_case.sent_on),
            lab_case.at_lab_on.map(SqlDate),
            lab_case.shipped_on.map(SqlDate),
            lab_case.received_on.map(SqlDate),
            lab_case.invoice_cents,
            lab_case.invoice_number,
            lab_case.invoiced_on.map(SqlDate),
            lab_case.last_event_id,
        ],
    )?;
    for (position, plan_item_id) in (1_i64..).zip(&lab_case.plan_item_ids) {
        db.conn().execute(
            "INSERT INTO lab_case_item (plan_item_id, lab_case_id, position) \
             VALUES (?1, ?2, ?3) ON CONFLICT (plan_item_id) DO NOTHING",
            params![plan_item_id, lab_case.id, position],
        )?;
    }
    Ok(())
}

fn lifecycle_error(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[derive(Debug)]
struct UnknownLabCaseEvent;

impl std::fmt::Display for UnknownLabCaseEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("unknown lab case event")
    }
}

impl std::error::Error for UnknownLabCaseEvent {}
