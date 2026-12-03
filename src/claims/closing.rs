use super::CLAIM_TABLE;
use super::CLOSE_CLAIM;
use super::CLOSED_EVENT;
use super::ClaimError;
use super::ClaimEvent;
use super::ClaimProjection;
use super::DISCARD_CLAIM;
use super::DISCARDED_EVENT;
use super::EMPTY_PAYLOAD;
use super::SCHEMA_VERSION;
use super::claim_offices;
use super::creation::create_follow;
use super::eob::WriteOffShare;
use super::eob::post_split_write_off;
use super::stored::load_claim;
use super::stored::require_transition;
use crate::chart_events;
use crate::chart_events::NewEvent;
use crate::chart_events::StreamType;
use crate::clinical::writable_chart;
use crate::commands;
use crate::commands::Command;
use crate::commands::CommandRequest;
use crate::dates::SqlDate;
use crate::db::Db;
use crate::domain_events;
use crate::domain_events::DomainEventType;
use crate::domain_events::NewDomainEvent;
use chrono::NaiveDate;
use rusqlite::params;

pub(super) fn close(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, ClaimEvent::Closed)?;
    let follow_coverage_id = claim
        .next_coverage_id
        .as_deref()
        .filter(|_| leaves_a_remainder(&claim));
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: CLOSED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: EMPTY_PAYLOAD,
        },
    )?;
    if let Some(next_coverage_id) = follow_coverage_id {
        create_follow(db, &claim, next_coverage_id, command_id)?;
    } else if claim.follows_claim_id.is_some() || claim.next_coverage_id.is_some() {
        let shares = settling_shares(db, &claim)?;
        post_split_write_off(db, &shares, command_id)?;
    }
    commands::audit_success(
        db,
        request,
        CLOSE_CLAIM,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(event_id)
}

fn leaves_a_remainder(claim: &ClaimProjection) -> bool {
    claim
        .lines
        .iter()
        .map(|line| line.patient_cents + line.open_cents)
        .sum::<i64>()
        > 0
}

fn settling_shares(db: &Db, claim: &ClaimProjection) -> Result<Vec<WriteOffShare>, ClaimError> {
    let earlier = match claim.follows_claim_id.as_deref() {
        Some(id) => Some(load_claim(db, id)?.ok_or(ClaimError::UnknownClaim)?),
        None => None,
    };
    let mut shares = Vec::new();
    for line in &claim.lines {
        let earlier_line = earlier.as_ref().and_then(|prior| {
            prior
                .lines
                .iter()
                .find(|other| other.procedure_id == line.procedure_id)
        });
        let settling = if line.payer_allowed_cents.is_some() {
            Some(line)
        } else {
            earlier_line.filter(|prior| prior.payer_allowed_cents.is_some())
        };
        let Some(settling) = settling else {
            continue;
        };
        if settling.write_off_cents == 0 {
            continue;
        }
        match &earlier {
            None => shares.push(WriteOffShare {
                procedure_id: line.procedure_id.clone(),
                claim_id: claim.id.clone(),
                amount_cents: settling.write_off_cents,
            }),
            Some(prior) => {
                let held = earlier_line
                    .map(|prior_line| prior_line.write_off_cents)
                    .unwrap_or(0);
                let to_earlier = settling.write_off_cents.min(held);
                let to_follow = settling.write_off_cents - to_earlier;
                if to_earlier > 0 {
                    shares.push(WriteOffShare {
                        procedure_id: line.procedure_id.clone(),
                        claim_id: prior.id.clone(),
                        amount_cents: to_earlier,
                    });
                }
                if to_follow > 0 {
                    shares.push(WriteOffShare {
                        procedure_id: line.procedure_id.clone(),
                        claim_id: claim.id.clone(),
                        amount_cents: to_follow,
                    });
                }
            }
        }
    }
    Ok(shares)
}

pub(super) struct PayerWords<'a> {
    code: &'a str,
    text: &'a str,
}

impl<'a> PayerWords<'a> {
    pub(super) fn of(code: &'a str, text: &'a str) -> Result<Self, ClaimError> {
        let (code, text) = (code.trim(), text.trim());
        if code.is_empty() {
            return Err(ClaimError::RefusalCodeRequired);
        }
        if text.is_empty() {
            return Err(ClaimError::RefusalTextRequired);
        }
        Ok(PayerWords { code, text })
    }
}

pub(super) struct PayerDecision<'a> {
    pub(super) operation: &'static str,
    pub(super) event: ClaimEvent,
    pub(super) words: PayerWords<'a>,
    pub(super) appeal_due_on: Option<NaiveDate>,
}

pub(super) fn refuse(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    decision: &PayerDecision,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let PayerDecision {
        operation,
        event,
        words,
        appeal_due_on,
    } = decision;
    let (operation, event) = (*operation, *event);
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, event)?;
    let payload: String = db.conn().query_row(
        "SELECT CASE WHEN ?3 IS NULL THEN json_object('code', ?1, 'text', ?2) \
                ELSE json_object('code', ?1, 'text', ?2, 'appeal_due_on', ?3) END",
        params![words.code, words.text, appeal_due_on.map(SqlDate)],
        |row| row.get(0),
    )?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: event.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if event == ClaimEvent::Denied {
        let offices = claim_offices(db, claim_id)?;
        domain_events::append_domain_event(
            db,
            command_id,
            &NewDomainEvent {
                event_type: DomainEventType::ClaimDenied,
                entity_kind: CLAIM_TABLE,
                entity_id: claim_id,
                office_id: offices.first().map(String::as_str),
                patient_id: Some(&owner.patient_id),
                payload_json: serde_json::json!({
                    "chart_id": claim.chart_id,
                    "coverage_id": claim.coverage_id,
                    "reason_code": words.code,
                })
                .to_string(),
            },
        )?;
    }
    Ok(event_id)
}

pub(super) fn discard(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, ClaimEvent::Discarded)?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: DISCARDED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: EMPTY_PAYLOAD,
        },
    )?;
    commands::audit_success(
        db,
        request,
        DISCARD_CLAIM,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(event_id)
}
