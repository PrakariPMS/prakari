use super::ACKNOWLEDGE_CLAIM_SUBMISSION;
use super::ACKNOWLEDGED_EVENT;
use super::CLAIM_TABLE;
use super::ClaimError;
use super::ClaimEvent;
use super::OVERRIDE_FILING_LIMIT;
use super::SCHEMA_VERSION;
use super::SUBMITTED_EVENT;
use super::Submission;
use super::claim_offices;
use super::scrub;
use super::scrub::Problem;
use super::scrub::ProblemSeverity;
use super::scrub::filing_limit_overrun;
use super::stored::current_payload;
use super::stored::load_claim;
use super::stored::require_transition;
use crate::chart_events;
use crate::chart_events::NewEvent;
use crate::chart_events::StreamType;
use crate::clinical::writable_chart;
use crate::commands;
use crate::commands::Command;
use crate::commands::CommandRequest;
use crate::db::Db;
use crate::domain_events;
use crate::domain_events::DomainEventType;
use crate::domain_events::NewDomainEvent;
use crate::messaging;
use crate::messaging::CLAIM_SUBMISSION_KIND;
use crate::messaging::CLEARINGHOUSE_DESTINATION;
use rusqlite::params;

pub(super) fn submit(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    submission: Submission,
    override_reason: Option<&str>,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, ClaimEvent::Submitted)?;
    super::creation::auto_attach_perio_chart_before_submit(db, &claim, command_id)?;
    let reason = override_reason.filter(|reason| !reason.trim().is_empty());
    let blocking: Vec<Problem> = scrub(db, &claim)?
        .into_iter()
        .filter(|problem| problem.severity == ProblemSeverity::Error || reason.is_none())
        .collect();
    if !blocking.is_empty() {
        return Err(ClaimError::ScrubFailed { problems: blocking });
    }
    let overrun = match reason {
        Some(_) => filing_limit_overrun(db, &claim)?,
        None => None,
    };
    let recorded_at = db.now_utc();
    let outbox_message_id = match submission {
        Submission::Paper => None,
        Submission::Clearinghouse => Some(enqueue_submission(db, claim_id, command_id)?),
    };
    let attachments_sent_json = attachments_sent_json(db, claim_id)?;
    let payload: String = db.conn().query_row(
        "SELECT CASE WHEN ?3 IS NULL THEN json_object('method', ?1, 'outbox_message_id', ?2, \
                                                      'attachments_sent', json(?6)) \
                ELSE json_object('method', ?1, 'outbox_message_id', ?2, \
                                 'attachments_sent', json(?6), \
                                 'filing_limit_override', \
                                 json_object('days_old', ?3, 'limit_days', ?4, 'reason', ?5)) END",
        params![
            submission.method(),
            outbox_message_id,
            overrun.as_ref().map(|overrun| overrun.days_old),
            overrun.as_ref().map(|overrun| overrun.limit_days),
            reason,
            attachments_sent_json,
        ],
        |row| row.get(0),
    )?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        recorded_at,
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: SUBMITTED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        submission.operation(),
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if overrun.is_some() {
        commands::audit_success(
            db,
            request,
            OVERRIDE_FILING_LIMIT,
            CLAIM_TABLE,
            claim_id,
            Some(&owner.patient_id),
            command_id,
        )?;
    }
    let offices = claim_offices(db, claim_id)?;
    domain_events::append_domain_event(
        db,
        command_id,
        &NewDomainEvent {
            event_type: DomainEventType::ClaimSubmitted,
            entity_kind: CLAIM_TABLE,
            entity_id: claim_id,
            office_id: offices.first().map(String::as_str),
            patient_id: Some(&owner.patient_id),
            payload_json: serde_json::json!({
                "chart_id": claim.chart_id,
                "coverage_id": claim.coverage_id,
                "method": submission.method(),
                "billed_cents": claim.fee_cents,
            })
            .to_string(),
        },
    )?;
    Ok(event_id)
}

fn attachments_sent_json(db: &Db, claim_id: &str) -> rusqlite::Result<String> {
    let current = current_payload(db, claim_id)?;
    db.conn().query_row(
        "SELECT COALESCE(json_group_array(json_extract(value, '$.document_id')), '[]') \
         FROM json_each(?1, '$.attachments') \
         WHERE json_extract(value, '$.document_id') IS NOT NULL",
        [&current],
        |row| row.get(0),
    )
}

fn enqueue_submission(db: &Db, claim_id: &str, command_id: &str) -> rusqlite::Result<String> {
    let current = current_payload(db, claim_id)?;
    let payload: String = db.conn().query_row(
        "SELECT json_object('claim_id', ?1, 'claim', json(?2))",
        params![claim_id, current],
        |row| row.get(0),
    )?;
    messaging::enqueue(
        db,
        command_id,
        CLEARINGHOUSE_DESTINATION,
        CLAIM_SUBMISSION_KIND,
        &payload,
    )
}

pub(crate) fn append_acknowledged(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    outbox_message_id: &str,
    reference: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, ClaimEvent::Acknowledged)?;
    #[derive(serde::Serialize)]
    struct AcknowledgedPayload<'a> {
        outbox_message_id: &'a str,
        reference: &'a str,
    }
    let payload = crate::db::to_json(&AcknowledgedPayload {
        outbox_message_id,
        reference,
    })?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: ACKNOWLEDGED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        ACKNOWLEDGE_CLAIM_SUBMISSION,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(event_id)
}
