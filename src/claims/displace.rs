use super::ADJUDICATE_CLAIM;
use super::ADJUDICATE_STEP;
use super::ClaimError;
use super::ClaimProjection;
use super::EobLine;
use super::NewEob;
use super::eob::first_adjudication_next_coverage;
use super::eob::holds_the_write_off;
use super::eob::procedure_code;
use super::eob::step_key;
use super::eob::validated_claim;
use crate::commands;
use crate::commands::CommandError;
use crate::commands::CommandRequest;
use crate::db::Db;
use crate::journal;
use crate::journal::EntryState;
use crate::permissions::Access;
use crate::permissions::Permission;
use crate::receipts;
use crate::receipts::NewAllocation;
use rusqlite::params;

const DISPLACE_STEP: &str = "displace";
const REAPPLY_STEP: &str = "reapply";
const PERSON_PAYER: &str = "person";

struct Candidate {
    allocation_id: String,
    receipt_id: String,
    office_id: String,
    amount_cents: i64,
}

struct Release {
    allocation_id: String,
    receipt_id: String,
    procedure_id: String,
    amount_cents: i64,
    reapplied_cents: i64,
}

struct Shortfall {
    left_cents: i64,
    requested_cents: i64,
}

struct LinePlan {
    procedure_id: String,
    code: String,
    releases: Vec<Release>,
    offices: Vec<String>,
    shortfall: Option<Shortfall>,
}

struct Plan {
    lines: Vec<LinePlan>,
}

impl Plan {
    fn displaced_cents(&self) -> i64 {
        self.lines
            .iter()
            .flat_map(|line| &line.releases)
            .map(|release| release.amount_cents - release.reapplied_cents)
            .sum()
    }

    fn codes(&self) -> Vec<String> {
        self.lines.iter().map(|line| line.code.clone()).collect()
    }

    fn offices(&self) -> Vec<String> {
        let mut offices: Vec<String> = self
            .lines
            .iter()
            .flat_map(|line| line.offices.iter().cloned())
            .collect();
        offices.sort();
        offices.dedup();
        offices
    }

    fn shortfall(&self) -> Option<ClaimError> {
        self.lines.iter().find_map(|line| {
            line.shortfall
                .as_ref()
                .map(|shortfall| ClaimError::EobExceedsCharge {
                    procedure_id: line.procedure_id.clone(),
                    code: line.code.clone(),
                    left_cents: shortfall.left_cents,
                    requested_cents: shortfall.requested_cents,
                })
        })
    }
}

pub(super) fn make_room(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    confirmed_displaced_cents: Option<i64>,
    balance_billing_override: Option<&str>,
) -> Result<(), CommandError> {
    if is_replay(db, request)? {
        return Ok(());
    }
    let claim = validated_claim(
        db,
        request.user_id,
        eob.claim_id,
        eob.lines,
        balance_billing_override,
    )?;
    let plan = plan(db, &claim, eob)?;
    require_money_receive(db, request, &plan.offices())?;
    if let Some(shortfall) = plan.shortfall() {
        return Err(shortfall.into());
    }
    let displaced_cents = plan.displaced_cents();
    let carrier = carrier_name(db, &claim.carrier_id)?;
    if displaced_cents > 0 && confirmed_displaced_cents != Some(displaced_cents) {
        return Err(ClaimError::EobDisplacesPatientPayments {
            carrier,
            codes: plan.codes(),
            displaced_cents,
        }
        .into());
    }
    let reason = format!("{carrier} paid this charge");
    for release in plan.lines.iter().flat_map(|line| &line.releases) {
        release_allocation(db, request, release, &reason)?;
    }
    Ok(())
}

pub(super) fn displaced_cents(db: &Db, request: &CommandRequest) -> rusqlite::Result<i64> {
    let displaced = format!("{}:{DISPLACE_STEP}:", request.idempotency_key);
    let reapplied = format!("{}:{REAPPLY_STEP}:", request.idempotency_key);
    db.conn().query_row(
        "SELECT \
           COALESCE((SELECT SUM(allocation.amount_cents) FROM allocation \
                     JOIN command ON command.id = allocation.reversed_by_command_id \
                     WHERE command.user_id = ?1 \
                       AND substr(command.idempotency_key, 1, length(?2)) = ?2), 0) \
         - COALESCE((SELECT SUM(allocation.amount_cents) FROM allocation \
                     JOIN command ON command.id = allocation.command_id \
                     WHERE command.user_id = ?1 \
                       AND substr(command.idempotency_key, 1, length(?3)) = ?3), 0)",
        params![request.user_id, displaced, reapplied],
        |row| row.get(0),
    )
}

fn is_replay(db: &Db, request: &CommandRequest) -> Result<bool, CommandError> {
    let adjudicate_key = step_key(request, ADJUDICATE_STEP);
    let adjudicate_request = CommandRequest {
        idempotency_key: &adjudicate_key,
        ..*request
    };
    Ok(commands::stored_command_id(db, ADJUDICATE_CLAIM, &adjudicate_request)?.is_some())
}

fn plan(db: &Db, claim: &ClaimProjection, eob: &NewEob) -> Result<Plan, ClaimError> {
    let next_coverage_id = first_adjudication_next_coverage(db, claim)?;
    let timing = write_off_timing(claim, next_coverage_id.as_deref(), eob.lines);
    let mut lines = Vec::new();
    for line in eob.lines {
        if let Some(planned) = line_plan(db, claim, line, timing)? {
            lines.push(planned);
        }
    }
    Ok(Plan { lines })
}

fn line_plan(
    db: &Db,
    claim: &ClaimProjection,
    line: &EobLine,
    timing: WriteOffTiming,
) -> Result<Option<LinePlan>, ClaimError> {
    let money = journal::standing_money_on_procedure(db, line.procedure_id)?;
    let requested_cents = requested_cents(claim, line, timing);
    let need_cents = requested_cents - money.receivable_cents;
    if !money.posted || need_cents <= 0 {
        return Ok(None);
    }
    let candidates = candidates(db, line.procedure_id)?;
    let displaceable_cents: i64 = candidates
        .iter()
        .map(|candidate| candidate.amount_cents)
        .sum();
    let mut offices = Vec::new();
    for candidate in &candidates {
        offices.extend(receipts::posting_offices(
            db,
            Some(&candidate.office_id),
            [line.procedure_id],
        )?);
    }
    let shortfall = (need_cents > displaceable_cents).then_some(Shortfall {
        left_cents: money.receivable_cents + displaceable_cents,
        requested_cents,
    });
    let releases = match shortfall {
        Some(_) => Vec::new(),
        None => releases(candidates, need_cents, line.procedure_id),
    };
    Ok(Some(LinePlan {
        procedure_id: line.procedure_id.to_string(),
        code: procedure_code_of(db, claim, line)?,
        releases,
        offices,
        shortfall,
    }))
}

#[derive(Clone, Copy)]
enum WriteOffTiming {
    PostedNow,
    PostedAtClose,
    HeldLonger,
}

fn write_off_timing(
    claim: &ClaimProjection,
    next_coverage_id: Option<&str>,
    eob: &[EobLine],
) -> WriteOffTiming {
    if !holds_the_write_off(claim, next_coverage_id) {
        return WriteOffTiming::PostedNow;
    }
    if eob.iter().any(|line| line.open_cents > 0) {
        return WriteOffTiming::HeldLonger;
    }
    let follow_follows = claim.next_coverage_id.is_some() || next_coverage_id.is_some();
    let patient_cents: i64 = claim
        .lines
        .iter()
        .map(|claimed| claimed.patient_cents)
        .sum::<i64>()
        + eob.iter().map(|line| line.patient_cents).sum::<i64>();
    if follow_follows && patient_cents > 0 {
        WriteOffTiming::HeldLonger
    } else {
        WriteOffTiming::PostedAtClose
    }
}

fn requested_cents(claim: &ClaimProjection, line: &EobLine, timing: WriteOffTiming) -> i64 {
    let stated_cents = claim
        .lines
        .iter()
        .find(|claimed| claimed.procedure_id == line.procedure_id)
        .map_or(0, |claimed| claimed.write_off_cents);
    let write_off_cents = match timing {
        WriteOffTiming::PostedNow => line.write_off_cents,
        WriteOffTiming::PostedAtClose => stated_cents + line.write_off_cents,
        WriteOffTiming::HeldLonger => 0,
    };
    line.insurer_cents + write_off_cents
}

fn procedure_code_of(db: &Db, claim: &ClaimProjection, line: &EobLine) -> rusqlite::Result<String> {
    let claimed = claim
        .lines
        .iter()
        .find(|claimed| claimed.procedure_id == line.procedure_id)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    procedure_code(db, &claimed.procedure_code_id)
}

fn candidates(db: &Db, procedure_id: &str) -> rusqlite::Result<Vec<Candidate>> {
    let mut statement = db.conn().prepare(
        "SELECT allocation.id, allocation.receipt_id, receipt.office_id, allocation.amount_cents \
         FROM allocation JOIN receipt ON receipt.id = allocation.receipt_id \
         WHERE allocation.procedure_id = ?1 \
           AND allocation.reversed_by_command_id IS NULL \
           AND receipt.payer_kind = ?2 \
           AND NOT EXISTS (SELECT 1 FROM journal_entry \
                           WHERE journal_entry.command_id = receipt.command_id \
                             AND journal_entry.state = ?3) \
         ORDER BY allocation.position DESC",
    )?;
    statement
        .query_map(
            params![procedure_id, PERSON_PAYER, EntryState::Reversed.as_str()],
            |row| {
                Ok(Candidate {
                    allocation_id: row.get(0)?,
                    receipt_id: row.get(1)?,
                    office_id: row.get(2)?,
                    amount_cents: row.get(3)?,
                })
            },
        )?
        .collect()
}

fn releases(candidates: Vec<Candidate>, need_cents: i64, procedure_id: &str) -> Vec<Release> {
    let mut remaining_cents = need_cents;
    let mut releases = Vec::new();
    for candidate in candidates {
        if remaining_cents == 0 {
            break;
        }
        let reapplied_cents = (candidate.amount_cents - remaining_cents).max(0);
        remaining_cents -= candidate.amount_cents - reapplied_cents;
        releases.push(Release {
            allocation_id: candidate.allocation_id,
            receipt_id: candidate.receipt_id,
            procedure_id: procedure_id.to_string(),
            amount_cents: candidate.amount_cents,
            reapplied_cents,
        });
    }
    releases
}

fn require_money_receive(
    db: &Db,
    request: &CommandRequest,
    office_ids: &[String],
) -> Result<(), CommandError> {
    for access in commands::accesses_at(Permission::MoneyReceive, office_ids)
        .into_iter()
        .filter(|access: &Access| access.office_id.is_some())
    {
        commands::require_permission(db, request.user_id, &access)?;
    }
    Ok(())
}

fn carrier_name(db: &Db, carrier_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT name FROM carrier WHERE id = ?1",
        [carrier_id],
        |row| row.get(0),
    )
}

fn release_allocation(
    db: &Db,
    request: &CommandRequest,
    release: &Release,
    reason: &str,
) -> Result<(), CommandError> {
    let displace_key = format!(
        "{}:{DISPLACE_STEP}:{}",
        request.idempotency_key, release.allocation_id
    );
    receipts::unapply_allocation(
        db,
        &CommandRequest {
            idempotency_key: &displace_key,
            ..*request
        },
        &release.allocation_id,
        reason,
    )?;
    if release.reapplied_cents > 0 {
        let reapply_key = format!(
            "{}:{REAPPLY_STEP}:{}",
            request.idempotency_key, release.allocation_id
        );
        receipts::apply_patient_credit(
            db,
            &CommandRequest {
                idempotency_key: &reapply_key,
                ..*request
            },
            &release.receipt_id,
            &[NewAllocation {
                procedure_id: &release.procedure_id,
                amount_cents: release.reapplied_cents,
            }],
        )?;
    }
    Ok(())
}
