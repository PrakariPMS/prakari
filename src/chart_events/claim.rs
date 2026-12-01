use rusqlite::{OptionalExtension, params};

use crate::chart_events::{StoredEvent, StreamType, read_stream};
use crate::claims::{
    self, ClaimEvent, ClaimKind, ClaimLineProjection, ClaimProjection, ClaimRefusal, ClaimState,
    PayerRefusal, read_state, transition,
};
use crate::db::Db;

pub(crate) fn replay(db: &Db, claim_id: &str) -> rusqlite::Result<Option<ClaimProjection>> {
    read_stream(db, StreamType::Claim, claim_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, claim_id, projection, event)
        })
}

pub(super) fn project(db: &Db, claim_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let earlier = claims::load_claim(db, claim_id)?;
    let Some(next) = apply(db, claim_id, earlier.clone(), event)? else {
        return Ok(());
    };
    write_row(db, &next)?;
    let earlier_lines = earlier.map(|claim| claim.lines).unwrap_or_default();
    for line in next
        .lines
        .iter()
        .filter(|line| !earlier_lines.contains(line))
    {
        write_line(db, claim_id, line)?;
    }
    Ok(())
}

fn apply(
    db: &Db,
    claim_id: &str,
    previous: Option<ClaimProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<ClaimProjection>> {
    let claim_event =
        ClaimEvent::parse(&event.event_type).ok_or_else(|| lifecycle_error(UnknownClaimEvent))?;
    let state = previous
        .as_ref()
        .map(|claim| read_state(&claim.status))
        .transpose()?;
    let context = previous
        .as_ref()
        .map(ClaimProjection::context)
        .unwrap_or_default();
    let next_state = transition(state, claim_event, &context).map_err(lifecycle_error)?;
    let status = next_state.as_str().to_string();
    match claim_event {
        ClaimEvent::Created => Ok(Some(created_projection(db, claim_id, event)?)),
        ClaimEvent::Submitted => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            Ok(Some(ClaimProjection {
                status,
                submitted_at: Some(event.recorded_at.clone()),
                submission_method: Some(submission_method(db, event)?),
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        ClaimEvent::Acknowledged => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            Ok(Some(ClaimProjection {
                status,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        ClaimEvent::Adjudicated => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            let next_coverage_id = recorded_next_coverage(db, event)?.or(earlier.next_coverage_id);
            Ok(Some(ClaimProjection {
                status,
                next_coverage_id,
                last_event_id: event.id.clone(),
                lines: earlier
                    .lines
                    .into_iter()
                    .map(|line| adjudicated_line(db, event, line))
                    .collect::<rusqlite::Result<Vec<_>>>()?,
                ..earlier
            }))
        }
        ClaimEvent::Rejected | ClaimEvent::Denied => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            Ok(Some(ClaimProjection {
                status,
                payer_refusal: Some(refusal(db, next_state, event)?),
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        ClaimEvent::Closed | ClaimEvent::Discarded | ClaimEvent::Replaced => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            Ok(Some(ClaimProjection {
                status,
                last_event_id: event.id.clone(),
                ..earlier
            }))
        }
        ClaimEvent::Revised => {
            let earlier = previous.ok_or_else(|| lifecycle_error(ClaimRefusal::NoClaim))?;
            let revised_procedure_id: Option<String> = db.conn().query_row(
                "SELECT json_extract(?1, '$.procedure_id')",
                [&event.payload],
                |row| row.get(0),
            )?;
            let Some(revised_procedure_id) = revised_procedure_id else {
                return Ok(Some(ClaimProjection {
                    status,
                    last_event_id: event.id.clone(),
                    ..earlier
                }));
            };
            let lines = earlier
                .lines
                .into_iter()
                .map(|line| {
                    if line.procedure_id == revised_procedure_id {
                        revised_line(db, event, line.line_number)
                    } else {
                        shared_expected_line(db, event, line)
                    }
                })
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Some(ClaimProjection {
                status,
                fee_cents: db.conn().query_row(
                    "SELECT json_extract(?1, '$.fee_cents')",
                    [&event.payload],
                    |row| row.get(0),
                )?,
                last_event_id: event.id.clone(),
                lines,
                ..earlier
            }))
        }
    }
}

fn recorded_next_coverage(db: &Db, event: &StoredEvent) -> rusqlite::Result<Option<String>> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.next_coverage_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn adjudicated_line(
    db: &Db,
    event: &StoredEvent,
    line: ClaimLineProjection,
) -> rusqlite::Result<ClaimLineProjection> {
    let (allowed, write_off, paid, patient, open) = db.conn().query_row(
        "SELECT json_extract(value, '$.allowed_cents'), json_extract(value, '$.write_off_cents'), \
                json_extract(value, '$.paid_cents'), json_extract(value, '$.patient_cents'), \
                COALESCE(json_extract(value, '$.open_cents'), 0) \
         FROM json_each(?1, '$.lines') WHERE json_extract(value, '$.procedure_id') = ?2",
        params![event.payload, line.procedure_id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        },
    )?;
    Ok(ClaimLineProjection {
        payer_allowed_cents: Some(allowed),
        write_off_cents: line.write_off_cents + write_off,
        paid_cents: line.paid_cents + paid,
        patient_cents: line.patient_cents + patient,
        open_cents: open,
        last_event_id: event.id.clone(),
        ..line
    })
}

fn refusal(db: &Db, kind: ClaimState, event: &StoredEvent) -> rusqlite::Result<PayerRefusal> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.code'), json_extract(?1, '$.text'), \
                json_extract(?1, '$.appeal_due_on')",
        [&event.payload],
        |row| {
            Ok(PayerRefusal {
                kind: kind.as_str().to_string(),
                code: row.get(0)?,
                text: row.get(1)?,
                appeal_due_on: row.get(2)?,
            })
        },
    )
}

fn shared_expected_line(
    db: &Db,
    event: &StoredEvent,
    line: ClaimLineProjection,
) -> rusqlite::Result<ClaimLineProjection> {
    let shared: Option<(Option<i64>, Option<i64>)> = db
        .conn()
        .query_row(
            "SELECT json_extract(value, '$.expected_cents'), \
                    json_extract(value, '$.expected_deductible_cents') \
             FROM json_each(?1, '$.shared_expected') \
             WHERE json_extract(value, '$.procedure_id') = ?2",
            params![event.payload, line.procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match shared {
        Some((expected_cents, expected_deductible_cents)) => ClaimLineProjection {
            expected_cents,
            expected_deductible_cents,
            last_event_id: event.id.clone(),
            ..line
        },
        None => line,
    })
}

fn revised_line(
    db: &Db,
    event: &StoredEvent,
    line_number: i64,
) -> rusqlite::Result<ClaimLineProjection> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.procedure_id'), json_extract(?1, '$.line.procedure_code_id'), \
                json_extract(?1, '$.line.code_edition'), json_extract(?1, '$.line.fee_cents'), \
                json_extract(?1, '$.line.allowed_cents'), \
                json_extract(?1, '$.line.expected_cents'), \
                json_extract(?1, '$.line.expected_deductible_cents'), \
                json_extract(?1, '$.line.clinical_warning')",
        [&event.payload],
        |row| {
            Ok(ClaimLineProjection {
                line_number,
                procedure_id: row.get(0)?,
                procedure_code_id: row.get(1)?,
                code_edition: row.get(2)?,
                fee_cents: row.get(3)?,
                allowed_cents: row.get(4)?,
                expected_cents: row.get(5)?,
                expected_deductible_cents: row.get(6)?,
                clinical_warning: row.get(7)?,
                last_event_id: event.id.clone(),
                ..ClaimLineProjection::default()
            })
        },
    )
}

fn lifecycle_error(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[derive(Debug)]
struct UnknownClaimEvent;

impl std::fmt::Display for UnknownClaimEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("claim event is not a built lifecycle event")
    }
}

impl std::error::Error for UnknownClaimEvent {}

fn created_projection(
    db: &Db,
    claim_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<ClaimProjection> {
    let mut statement = db.conn().prepare(
        "SELECT CAST(key AS INTEGER) + 1, json_extract(value, '$.procedure_id'), \
                json_extract(value, '$.procedure_code_id'), json_extract(value, '$.code_edition'), \
                json_extract(value, '$.fee_cents'), json_extract(value, '$.allowed_cents'), \
                json_extract(value, '$.expected_cents'), \
                json_extract(value, '$.expected_deductible_cents'), \
                json_extract(value, '$.clinical_warning') \
         FROM json_each(?1, '$.lines') ORDER BY CAST(key AS INTEGER)",
    )?;
    let lines = statement
        .query_map([&event.payload], |row| {
            Ok(ClaimLineProjection {
                line_number: row.get(0)?,
                procedure_id: row.get(1)?,
                procedure_code_id: row.get(2)?,
                code_edition: row.get(3)?,
                fee_cents: row.get(4)?,
                allowed_cents: row.get(5)?,
                expected_cents: row.get(6)?,
                expected_deductible_cents: row.get(7)?,
                clinical_warning: row.get(8)?,
                last_event_id: event.id.clone(),
                ..ClaimLineProjection::default()
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    db.conn().query_row(
        "SELECT json_extract(?1, '$.coverage.coverage_id'), \
                json_extract(?1, '$.coverage.plan_id'), \
                json_extract(?1, '$.coverage.carrier_id'), \
                json_extract(?1, '$.fee_cents'), \
                json_extract(?1, '$.follows_claim_id'), \
                json_extract(?1, '$.replaces_claim_id'), \
                json_extract(?1, '$.predetermination_id'), \
                COALESCE(json_extract(?1, '$.claim_kind'), 'ffs')",
        [&event.payload],
        |row| {
            let claim_kind: String = row.get(7)?;
            Ok(ClaimProjection {
                id: claim_id.to_string(),
                chart_id: event.chart_id.clone(),
                coverage_id: row.get(0)?,
                insurance_plan_id: row.get(1)?,
                carrier_id: row.get(2)?,
                claim_kind: ClaimKind::parse(&claim_kind).ok_or(rusqlite::Error::InvalidQuery)?,
                fee_cents: row.get(3)?,
                status: ClaimState::Created.as_str().to_string(),
                submitted_at: None,
                submission_method: None,
                follows_claim_id: row.get(4)?,
                replaces_claim_id: row.get(5)?,
                next_coverage_id: None,
                predetermination_id: row.get(6)?,
                payer_refusal: None,
                last_event_id: event.id.clone(),
                lines,
            })
        },
    )
}

fn submission_method(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.method')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn write_row(db: &Db, claim: &ClaimProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO claim (id, chart_id, coverage_id, insurance_plan_id, carrier_id, fee_cents, \
                            status, submitted_at, submission_method, follows_claim_id, \
                            replaces_claim_id, payer_refusal, payer_reason_code, payer_reason_text, \
                            appeal_due_on, last_event_id, next_coverage_id, predetermination_id, \
                            claim_kind) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
                 ?19) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, coverage_id = excluded.coverage_id, \
           insurance_plan_id = excluded.insurance_plan_id, carrier_id = excluded.carrier_id, \
           fee_cents = excluded.fee_cents, status = excluded.status, \
           submitted_at = excluded.submitted_at, submission_method = excluded.submission_method, \
           follows_claim_id = excluded.follows_claim_id, \
           replaces_claim_id = excluded.replaces_claim_id, \
           payer_refusal = excluded.payer_refusal, payer_reason_code = excluded.payer_reason_code, \
           payer_reason_text = excluded.payer_reason_text, appeal_due_on = excluded.appeal_due_on, \
           last_event_id = excluded.last_event_id, next_coverage_id = excluded.next_coverage_id, \
           predetermination_id = excluded.predetermination_id, claim_kind = excluded.claim_kind",
        params![
            claim.id,
            claim.chart_id,
            claim.coverage_id,
            claim.insurance_plan_id,
            claim.carrier_id,
            claim.fee_cents,
            claim.status,
            claim.submitted_at,
            claim.submission_method,
            claim.follows_claim_id,
            claim.replaces_claim_id,
            claim.payer_refusal.as_ref().map(|refusal| &refusal.kind),
            claim.payer_refusal.as_ref().map(|refusal| &refusal.code),
            claim.payer_refusal.as_ref().map(|refusal| &refusal.text),
            claim
                .payer_refusal
                .as_ref()
                .and_then(|refusal| refusal.appeal_due_on.as_ref()),
            claim.last_event_id,
            claim.next_coverage_id,
            claim.predetermination_id,
            claim.claim_kind.as_str(),
        ],
    )?;
    Ok(())
}

fn write_line(db: &Db, claim_id: &str, line: &ClaimLineProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO claim_line (claim_id, line_number, procedure_id, procedure_code_id, \
                                 code_edition, fee_cents, allowed_cents, last_event_id, \
                                 expected_cents, expected_deductible_cents, payer_allowed_cents, \
                                 write_off_cents, paid_cents, patient_cents, open_cents, \
                                 clinical_warning) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
         ON CONFLICT (claim_id, line_number) DO UPDATE SET \
           procedure_id = excluded.procedure_id, procedure_code_id = excluded.procedure_code_id, \
           code_edition = excluded.code_edition, fee_cents = excluded.fee_cents, \
           allowed_cents = excluded.allowed_cents, last_event_id = excluded.last_event_id, \
           expected_cents = excluded.expected_cents, \
           expected_deductible_cents = excluded.expected_deductible_cents, \
           payer_allowed_cents = excluded.payer_allowed_cents, \
           write_off_cents = excluded.write_off_cents, paid_cents = excluded.paid_cents, \
           patient_cents = excluded.patient_cents, open_cents = excluded.open_cents, \
           clinical_warning = excluded.clinical_warning",
        params![
            claim_id,
            line.line_number,
            line.procedure_id,
            line.procedure_code_id,
            line.code_edition,
            line.fee_cents,
            line.allowed_cents,
            line.last_event_id,
            line.expected_cents,
            line.expected_deductible_cents,
            line.payer_allowed_cents,
            line.write_off_cents,
            line.paid_cents,
            line.patient_cents,
            line.open_cents,
            line.clinical_warning,
        ],
    )?;
    Ok(())
}
