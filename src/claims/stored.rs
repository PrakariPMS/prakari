use super::CREATED_EVENT;
use super::ClaimError;
use super::ClaimEvent;
use super::ClaimKind;
use super::ClaimLineProjection;
use super::ClaimProjection;
use super::ClaimState;
use super::OFFICE_CHART_ROLE;
use super::PayerRefusal;
use super::REVISED_EVENT;
use super::transition;
use crate::chart_events;
use crate::chart_events::StreamType;
use crate::clinical::patient_of_chart;
use crate::db::Db;
use rusqlite::OptionalExtension;
use rusqlite::params;

pub(super) fn office_chart_of(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn load_claim(db: &Db, claim_id: &str) -> rusqlite::Result<Option<ClaimProjection>> {
    let claim = db
        .conn()
        .query_row(
            "SELECT id, chart_id, coverage_id, insurance_plan_id, carrier_id, fee_cents, status, \
                    submitted_at, submission_method, last_event_id, follows_claim_id, \
                    replaces_claim_id, payer_refusal, payer_reason_code, payer_reason_text, \
                    appeal_due_on, next_coverage_id, predetermination_id, claim_kind \
             FROM claim WHERE id = ?1",
            [claim_id],
            |row| {
                let claim_kind: String = row.get(18)?;
                Ok(ClaimProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    coverage_id: row.get(2)?,
                    insurance_plan_id: row.get(3)?,
                    carrier_id: row.get(4)?,
                    claim_kind: ClaimKind::parse(&claim_kind)
                        .ok_or(rusqlite::Error::InvalidQuery)?,
                    fee_cents: row.get(5)?,
                    status: row.get(6)?,
                    submitted_at: row.get(7)?,
                    submission_method: row.get(8)?,
                    last_event_id: row.get(9)?,
                    follows_claim_id: row.get(10)?,
                    replaces_claim_id: row.get(11)?,
                    next_coverage_id: row.get(16)?,
                    predetermination_id: row.get(17)?,
                    payer_refusal: stored_refusal(row)?,
                    lines: Vec::new(),
                })
            },
        )
        .optional()?;
    claim
        .map(|claim| {
            Ok(ClaimProjection {
                lines: stored_lines(db, claim_id)?,
                ..claim
            })
        })
        .transpose()
}

fn stored_refusal(row: &rusqlite::Row) -> rusqlite::Result<Option<PayerRefusal>> {
    let kind: Option<String> = row.get(12)?;
    kind.map(|kind| {
        Ok(PayerRefusal {
            kind,
            code: row.get(13)?,
            text: row.get(14)?,
            appeal_due_on: row.get(15)?,
        })
    })
    .transpose()
}

pub(super) fn patient_of_claim(db: &Db, claim_id: &str) -> rusqlite::Result<Option<String>> {
    match load_claim(db, claim_id)? {
        Some(claim) => patient_of_chart(db, &claim.chart_id),
        None => Ok(None),
    }
}

fn stored_lines(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<ClaimLineProjection>> {
    let mut statement = db.conn().prepare(
        "SELECT line_number, procedure_id, procedure_code_id, code_edition, fee_cents, \
                allowed_cents, last_event_id, expected_cents, expected_deductible_cents, \
                payer_allowed_cents, write_off_cents, paid_cents, patient_cents, open_cents, \
                clinical_warning \
         FROM claim_line WHERE claim_id = ?1 ORDER BY line_number",
    )?;
    statement
        .query_map([claim_id], |row| {
            Ok(ClaimLineProjection {
                line_number: row.get(0)?,
                procedure_id: row.get(1)?,
                procedure_code_id: row.get(2)?,
                code_edition: row.get(3)?,
                fee_cents: row.get(4)?,
                allowed_cents: row.get(5)?,
                last_event_id: row.get(6)?,
                expected_cents: row.get(7)?,
                expected_deductible_cents: row.get(8)?,
                payer_allowed_cents: row.get(9)?,
                write_off_cents: row.get(10)?,
                paid_cents: row.get(11)?,
                patient_cents: row.get(12)?,
                open_cents: row.get(13)?,
                clinical_warning: row.get(14)?,
            })
        })?
        .collect()
}

pub(super) fn created_event_payload(db: &Db, claim_id: &str) -> rusqlite::Result<String> {
    chart_events::first_payload_of_type(db, StreamType::Claim, claim_id, CREATED_EVENT)
}

pub(crate) fn procedure_on_active_claim(db: &Db, procedure_id: &str) -> rusqlite::Result<bool> {
    Ok(claim_states_of(db, procedure_id)?
        .into_iter()
        .any(ClaimState::is_active))
}

pub(crate) fn procedure_on_submitted_claim(db: &Db, procedure_id: &str) -> rusqlite::Result<bool> {
    Ok(claim_states_of(db, procedure_id)?
        .into_iter()
        .any(ClaimState::is_submitted))
}

fn claim_states_of(db: &Db, procedure_id: &str) -> rusqlite::Result<Vec<ClaimState>> {
    let mut statement = db.conn().prepare(
        "SELECT claim.status FROM claim \
         JOIN claim_line line ON line.claim_id = claim.id \
         WHERE line.procedure_id = ?1",
    )?;
    let statuses = statement
        .query_map([procedure_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    statuses.iter().map(|status| read_state(status)).collect()
}

pub(crate) fn read_state(stored: &str) -> rusqlite::Result<ClaimState> {
    ClaimState::parse(stored).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(UnreadableClaimStatus),
        )
    })
}

pub(super) fn require_transition(
    claim: &ClaimProjection,
    event: ClaimEvent,
) -> Result<ClaimState, ClaimError> {
    let state = read_state(&claim.status).map_err(ClaimError::Database)?;
    transition(Some(state), event, &claim.context()).map_err(ClaimError::from)
}

#[derive(Debug)]
struct UnreadableClaimStatus;

impl std::fmt::Display for UnreadableClaimStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("claim status is not a lifecycle state")
    }
}

impl std::error::Error for UnreadableClaimStatus {}

pub(super) fn current_payload(db: &Db, claim_id: &str) -> rusqlite::Result<String> {
    let events = chart_events::read_stream(db, StreamType::Claim, claim_id)?;
    let mut payload = created_event_payload(db, claim_id)?;
    for revision in events
        .iter()
        .filter(|event| event.event_type == REVISED_EVENT)
    {
        let has_line: bool = db.conn().query_row(
            "SELECT json_extract(?1, '$.procedure_id') IS NOT NULL",
            [&revision.payload],
            |row| row.get(0),
        )?;
        if has_line {
            payload = db.conn().query_row(
                "SELECT json_set(?1, \
                        '$.lines[' || (SELECT key FROM json_each(?1, '$.lines') \
                                       WHERE json_extract(value, '$.procedure_id') = \
                                             json_extract(?2, '$.procedure_id')) || ']', \
                        json(json_extract(?2, '$.line')), \
                        '$.fee_cents', json_extract(?2, '$.fee_cents'))",
                params![payload, revision.payload],
                |row| row.get(0),
            )?;
        }
        let has_attachments: bool = db.conn().query_row(
            "SELECT json_extract(?1, '$.attachments') IS NOT NULL",
            [&revision.payload],
            |row| row.get(0),
        )?;
        if has_attachments {
            payload = db.conn().query_row(
                "SELECT json_set(?1, '$.attachments', json(json_extract(?2, '$.attachments')))",
                params![payload, revision.payload],
                |row| row.get(0),
            )?;
        }
    }
    Ok(payload)
}
