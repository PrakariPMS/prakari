use chrono::NaiveDate;

use crate::chart_events;
use crate::clinical::{ClinicalError, patient_of_chart};
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::no_date;
use crate::db::Db;
use crate::journal::JournalError;
use crate::permissions::{Access, Permission};
use crate::receipts::{self, ReceiptError};

mod card;
mod carrier_receipt;
mod closing;
mod creation;
mod displace;
mod eob;
mod held_payment;
mod recoupment;
mod scrub;
mod stored;
mod submission;
mod unpost;

pub use card::{
    AttachableDocument, ClaimAction, ClaimAttachment, ClaimBilling, ClaimCard, ClaimCardLine,
    ClaimCoverage, ClaimEobLine, ClaimIdentifiers, ImportedClaimCard, PatientClaims,
    PredeterminationMismatch, PredeterminationMismatchField, UnclaimedDay, UnclaimedProcedure,
};
pub(crate) use card::{
    Claimable, active_line_figure, claimable_before, claimable_between, claimable_shares_on,
    claimable_year_shares, later_payer_open,
};
pub(crate) use creation::refreeze_line;
pub use held_payment::HeldPayment;
pub use scrub::{Problem, ProblemCode, ProblemField, ProblemSeverity};
pub(crate) use stored::{
    load_claim, procedure_on_active_claim, procedure_on_submitted_claim, read_state,
};
pub(crate) use submission::append_acknowledged;

use card::claims_of;
use carrier_receipt::post_insurance;
use closing::{PayerDecision, PayerWords, close, discard, refuse};
use creation::{attach_documents, create, replace};
use eob::{adjudicate, post_eob_steps};
use scrub::{
    anatomy_problems, attachment_problems, code_problem, filing_limit_overrun, identifier_problems,
    scrub_lines,
};
use stored::{current_payload, office_chart_of, patient_of_claim};
use submission::submit;

const CREATE_CLAIM: &str = "create_claim";
const ATTACH_CLAIM_DOCUMENTS: &str = "attach_claim_documents";
const SUBMIT_CLAIM_PAPER: &str = "submit_claim_paper";
const SUBMIT_CLAIM_CLEARINGHOUSE: &str = "submit_claim_clearinghouse";
const ADJUDICATE_CLAIM: &str = "adjudicate_claim";
const CLOSE_CLAIM: &str = "close_claim";
const DISCARD_CLAIM: &str = "discard_claim";
const REPLACE_CLAIM: &str = "replace_claim";
const REJECT_CLAIM: &str = "reject_claim";
const DENY_CLAIM: &str = "deny_claim";
const POST_INSURANCE_RECEIPT: &str = "post_insurance_receipt";
const POST_RECOUPMENT: &str = "post_recoupment";
const RECOUPMENT_TABLE: &str = "recoupment";
const UNPOST_CARRIER_PAYMENT: &str = "unpost_carrier_payment";
const APPLY_CARRIER_PAYMENT: &str = "apply_carrier_payment";
pub(crate) const ACKNOWLEDGE_CLAIM_SUBMISSION: &str = "acknowledge_claim_submission";
const CLAIM_TABLE: &str = "claim";
pub(crate) use prakari_rules::claim_lifecycle::{
    ACKNOWLEDGED_EVENT, ADJUDICATED_EVENT, CLOSED_EVENT, CREATED_EVENT, DENIED_EVENT,
    DISCARDED_EVENT, REJECTED_EVENT, REPLACED_EVENT, REVISED_EVENT, SUBMITTED_EVENT,
};
const OVERRIDE_FILING_LIMIT: &str = "override_filing_limit";
const OVERRIDE_BALANCE_BILLING: &str = "override_balance_billing";

pub use prakari_rules::claim_lifecycle::{
    ClaimContext, ClaimEvent, ClaimKind, ClaimRefusal, ClaimState, allowed_actions, transition,
};

const MANUAL_SOURCE: &str = "manual";
const CARRIER_PAYER: &str = "carrier";
const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const CONTRACTUAL_WRITE_OFF: &str = "contractual_write_off";
const UNDEPOSITED_FUNDS: &str = "undeposited_funds";
const BANK: &str = "bank";
const UNAPPLIED_PAYER_FUNDS: &str = "unapplied_payer_funds";
const REGISTERED_STATUS: &str = "registered";
const PAPER_METHOD: &str = "paper";
const CLEARINGHOUSE_METHOD: &str = "clearinghouse";
const CHECK_METHOD: &str = "check";
const EFT_METHOD: &str = "eft";
const SCHEMA_VERSION: i64 = 1;
const EMPTY_PAYLOAD: &str = "{}";
const PLACE_OF_SERVICE: &str = "11";
const POST_EOB: &str = "post_eob";
const ADJUDICATE_STEP: &str = "adjudicate";
const RECEIPT_STEP: &str = "receipt";
const CLOSE_STEP: &str = "close";

const PREPARE_CLAIMS: Access = Access {
    permission: Permission::ClaimPrepare,
    office_id: None,
};
const STORED_CLAIM: &str = "stored_claim";
const REPLAY_CLAIM: &str = "replay_claim";
const PATIENT_CLAIMS: &str = "patient_claims";
const ATTACHABLE_DOCUMENTS: &str = "attachable_documents";
const PATIENT_TABLE: &str = "patient";
const OFFICE_CHART_ROLE: &str = "office";
const VIEW_CLAIMS: Access = Access {
    permission: Permission::ClaimView,
    office_id: None,
};
const CLOSE_CLAIMS: Access = Access {
    permission: Permission::ClaimAdjudicate,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Submission {
    Paper,
    Clearinghouse,
}

impl Submission {
    fn operation(self) -> &'static str {
        match self {
            Self::Paper => SUBMIT_CLAIM_PAPER,
            Self::Clearinghouse => SUBMIT_CLAIM_CLEARINGHOUSE,
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Paper => PAPER_METHOD,
            Self::Clearinghouse => CLEARINGHOUSE_METHOD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewClaim<'a> {
    pub chart_id: &'a str,
    pub coverage_id: &'a str,
    pub procedure_ids: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EobLine<'a> {
    pub procedure_id: &'a str,
    pub allowed_cents: i64,
    pub write_off_cents: i64,
    pub insurer_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
    pub reason_codes: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewEob<'a> {
    pub claim_id: &'a str,
    pub office_id: &'a str,
    pub payment: EobPayment<'a>,
    pub lines: &'a [EobLine<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EobPayment<'a> {
    NewReceipt(InsurerPaymentMethod),
    HeldReceipt(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewCarrierApplication<'a> {
    pub receipt_id: &'a str,
    pub office_id: &'a str,
    pub allocations: &'a [ClaimAllocation<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EobPosted {
    pub receipt_id: Option<String>,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub displaced_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimAllocation<'a> {
    pub claim_id: &'a str,
    pub procedure_id: &'a str,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsurerPaymentMethod {
    Check,
    Eft,
}

impl InsurerPaymentMethod {
    fn stored(self) -> &'static str {
        match self {
            Self::Check => CHECK_METHOD,
            Self::Eft => EFT_METHOD,
        }
    }

    fn receiving_account_role(self) -> &'static str {
        match self {
            Self::Check => UNDEPOSITED_FUNDS,
            Self::Eft => BANK,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewInsuranceReceipt<'a> {
    pub office_id: &'a str,
    pub carrier_id: &'a str,
    pub method: InsurerPaymentMethod,
    pub amount_cents: i64,
    pub allocations: &'a [ClaimAllocation<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRecoupment<'a> {
    pub claim_id: &'a str,
    pub procedure_id: &'a str,
    pub amount_cents: i64,
    pub method: InsurerPaymentMethod,
    pub reason_code: Option<&'a str>,
    pub reason: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoupmentPosted {
    pub recoupment_id: String,
    pub entry_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaimLineProjection {
    pub line_number: i64,
    pub procedure_id: String,
    pub procedure_code_id: String,
    pub code_edition: String,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub last_event_id: String,
    pub expected_cents: Option<i64>,
    pub expected_deductible_cents: Option<i64>,
    pub payer_allowed_cents: Option<i64>,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
    pub clinical_warning: Option<String>,
}

impl ClaimLineProjection {
    pub fn owed_to_payer_cents(&self) -> i64 {
        match self.payer_allowed_cents {
            Some(_) => self.open_cents,
            None => self.fee_cents,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayerRefusal {
    pub kind: String,
    pub code: String,
    pub text: String,
    pub appeal_due_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimProjection {
    pub id: String,
    pub chart_id: String,
    pub coverage_id: String,
    pub insurance_plan_id: String,
    pub carrier_id: String,
    pub claim_kind: ClaimKind,
    pub fee_cents: i64,
    pub status: String,
    pub submitted_at: Option<String>,
    pub submission_method: Option<String>,
    pub follows_claim_id: Option<String>,
    pub replaces_claim_id: Option<String>,
    pub next_coverage_id: Option<String>,
    pub predetermination_id: Option<String>,
    pub payer_refusal: Option<PayerRefusal>,
    pub last_event_id: String,
    pub lines: Vec<ClaimLineProjection>,
}

impl ClaimProjection {
    pub fn context(&self) -> ClaimContext {
        ClaimContext {
            linked: self.follows_claim_id.is_some() || self.replaces_claim_id.is_some(),
        }
    }
}

#[derive(Debug)]
pub enum ClaimError {
    Chart(ClinicalError),
    UnknownClaim,
    NoProcedures,
    UnknownProcedure,
    ProcedureOnAnotherChart,
    ProcedureEnteredInError,
    ProcedureNotCompleted,
    ProcedureHasNoFee,
    ProcedureOnActiveClaim,
    UnknownPatient,
    UnknownCoverage,
    CoverageNotInForce,
    NoAllowedFee,
    AlreadyCreated,
    AlreadySubmitted,
    AlreadyAdjudicated,
    AlreadyRejected,
    AlreadyDenied,
    NotRefused,
    LinkedClaim,
    FollowClaimLineChanged,
    RefusalCodeRequired,
    RefusalTextRequired,
    AppealDeadlineRequired,
    NotSubmitted,
    AlreadyClosed,
    AlreadyDiscarded,
    EobAmountNegative,
    EobLinesDoNotMatchClaim,
    EobChangesNothing,
    EobDoesNotBalance {
        procedure_id: String,
        code: String,
        fee_cents: i64,
        accounted_cents: i64,
    },
    EobAllowedBelowPaid {
        procedure_id: String,
        code: String,
        allowed_cents: i64,
        paid_cents: i64,
    },
    BalanceBillingBlocked {
        procedure_id: String,
        code: String,
        contracted_allowed_cents: i64,
        attempted_cents: i64,
        overridable: bool,
    },
    BalanceBillingOverrideReasonRequired,
    EobExceedsCharge {
        procedure_id: String,
        code: String,
        left_cents: i64,
        requested_cents: i64,
    },
    EobDisplacesPatientPayments {
        carrier: String,
        codes: Vec<String>,
        displaced_cents: i64,
    },
    UnknownCarrier,
    ClaimCarrierMismatch,
    UnknownHeldPayment,
    HeldPaymentOfAnotherPayer,
    HeldPaymentNeedsAnAmount,
    HeldPaymentTooSmall {
        remainder_cents: i64,
        paid_cents: i64,
    },
    ProcedureNotOnClaim,
    RecoupmentReasonCodeEmpty,
    UnpostReasonRequired,
    NoPayerPaymentStands,
    PaymentAlreadyRecouped,
    RecoupmentExceedsPaid {
        recoupable_cents: i64,
        requested_cents: i64,
    },
    UnknownDocument,
    DocumentOnAnotherChart,
    DocumentNotRegistered,
    NoDocuments,
    ScrubFailed {
        problems: Vec<Problem>,
    },
    Receipt(ReceiptError),
    Journal(JournalError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ClaimError {
    fn from(failure: rusqlite::Error) -> Self {
        ClaimError::Database(failure)
    }
}

impl From<ReceiptError> for ClaimError {
    fn from(failure: ReceiptError) -> Self {
        ClaimError::Receipt(failure)
    }
}

impl From<JournalError> for ClaimError {
    fn from(failure: JournalError) -> Self {
        ClaimError::Journal(failure)
    }
}

impl From<ClaimRefusal> for ClaimError {
    fn from(refusal: ClaimRefusal) -> Self {
        match refusal {
            ClaimRefusal::NoClaim => ClaimError::UnknownClaim,
            ClaimRefusal::AlreadyCreated => ClaimError::AlreadyCreated,
            ClaimRefusal::AlreadySubmitted => ClaimError::AlreadySubmitted,
            ClaimRefusal::NotSubmitted => ClaimError::NotSubmitted,
            ClaimRefusal::AlreadyAdjudicated => ClaimError::AlreadyAdjudicated,
            ClaimRefusal::AlreadyRejected => ClaimError::AlreadyRejected,
            ClaimRefusal::AlreadyDenied => ClaimError::AlreadyDenied,
            ClaimRefusal::NotRefused => ClaimError::NotRefused,
            ClaimRefusal::LinkedClaim => ClaimError::LinkedClaim,
            ClaimRefusal::AlreadyClosed => ClaimError::AlreadyClosed,
            ClaimRefusal::AlreadyDiscarded => ClaimError::AlreadyDiscarded,
        }
    }
}

impl From<ClaimError> for CommandError {
    fn from(failure: ClaimError) -> Self {
        match failure {
            ClaimError::Database(failure) => CommandError::Database(failure),
            ClaimError::Receipt(failure) => failure.into(),
            ClaimError::Journal(failure) => failure.into(),
            other => CommandError::Claim(other),
        }
    }
}

pub fn create_claim(
    db: &Db,
    request: &CommandRequest,
    claim: &NewClaim,
) -> Result<String, CommandError> {
    create_claim_with_documents(db, request, claim, &[])
}

pub fn create_claim_with_documents(
    db: &Db,
    request: &CommandRequest,
    claim: &NewClaim,
    document_ids: &[&str],
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, claim.chart_id)?;
    commands::run_refusable(
        db,
        CREATE_CLAIM,
        request,
        PREPARE_CLAIMS,
        patient_id.as_deref(),
        |db, command_id| create(db, request, claim, document_ids, command_id),
    )
}

pub fn attach_claim_documents(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    document_ids: &[&str],
) -> Result<String, CommandError> {
    let patient_id = patient_of_claim(db, claim_id)?;
    commands::run_refusable(
        db,
        ATTACH_CLAIM_DOCUMENTS,
        request,
        PREPARE_CLAIMS,
        patient_id.as_deref(),
        |db, command_id| attach_documents(db, request, claim_id, document_ids, command_id),
    )
}

pub fn submit_claim_paper(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
) -> Result<String, CommandError> {
    submit_by(db, request, claim_id, Submission::Paper, None)
}

pub fn submit_claim_paper_with_override(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    override_reason: Option<&str>,
) -> Result<String, CommandError> {
    submit_by(db, request, claim_id, Submission::Paper, override_reason)
}

pub fn submit_claim_clearinghouse(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
) -> Result<String, CommandError> {
    submit_by(db, request, claim_id, Submission::Clearinghouse, None)
}

pub fn submit_claim_clearinghouse_with_override(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    override_reason: Option<&str>,
) -> Result<String, CommandError> {
    submit_by(
        db,
        request,
        claim_id,
        Submission::Clearinghouse,
        override_reason,
    )
}

fn submit_by(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    submission: Submission,
    override_reason: Option<&str>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_claim(db, claim_id)?;
    commands::run_refusable(
        db,
        submission.operation(),
        request,
        PREPARE_CLAIMS,
        patient_id.as_deref(),
        |db, command_id| {
            submit(
                db,
                request,
                claim_id,
                submission,
                override_reason,
                command_id,
            )
        },
    )
}

pub fn adjudicate_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    eob: &[EobLine],
) -> Result<String, CommandError> {
    adjudicate_claim_with_override(db, request, claim_id, eob, None)
}

pub fn adjudicate_claim_with_override(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    eob: &[EobLine],
    balance_billing_override: Option<&str>,
) -> Result<String, CommandError> {
    require_claim_permission(db, request, ADJUDICATE_CLAIM, Permission::ClaimAdjudicate)?;
    if balance_billing_override.is_some() {
        require_claim_permission(db, request, ADJUDICATE_CLAIM, Permission::MoneyReverseAny)?;
    }
    let patient_id = patient_of_claim(db, claim_id)?;
    let office_ids = claim_offices(db, claim_id)?;
    if balance_billing_override.is_some() {
        commands::run_entry(db, request, patient_id.as_deref(), |db| {
            for access in commands::accesses_at(Permission::ClaimAdjudicate, &office_ids) {
                commands::require_permission(db, request.user_id, &access)
                    .map_err(|failure| (ADJUDICATE_CLAIM, failure))?;
            }
            for access in commands::accesses_at(Permission::MoneyReverseAny, &office_ids) {
                commands::require_permission(db, request.user_id, &access)
                    .map_err(|failure| (ADJUDICATE_CLAIM, failure))?;
            }
            Ok(())
        })?;
    }
    commands::run_refusable_at_offices(
        db,
        ADJUDICATE_CLAIM,
        request,
        Permission::ClaimAdjudicate,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| {
            adjudicate(
                db,
                request,
                claim_id,
                eob,
                balance_billing_override,
                command_id,
            )
        },
    )
}

pub fn close_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
) -> Result<String, CommandError> {
    require_claim_permission(db, request, CLOSE_CLAIM, Permission::ClaimAdjudicate)?;
    let patient_id = patient_of_claim(db, claim_id)?;
    let office_ids = claim_offices(db, claim_id)?;
    commands::run_refusable_at_offices(
        db,
        CLOSE_CLAIM,
        request,
        Permission::ClaimAdjudicate,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| close(db, request, claim_id, command_id),
    )
}

pub fn discard_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_claim(db, claim_id)?;
    commands::run_refusable(
        db,
        DISCARD_CLAIM,
        request,
        PREPARE_CLAIMS,
        patient_id.as_deref(),
        |db, command_id| discard(db, request, claim_id, command_id),
    )
}

pub fn replace_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
) -> Result<String, CommandError> {
    require_claim_permission(db, request, REPLACE_CLAIM, Permission::ClaimPrepare)?;
    let patient_id = patient_of_claim(db, claim_id)?;
    let office_ids = claim_offices(db, claim_id)?;
    commands::run_refusable_at_offices(
        db,
        REPLACE_CLAIM,
        request,
        Permission::ClaimPrepare,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| replace(db, request, claim_id, command_id),
    )
}

pub fn reject_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    code: &str,
    text: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_claim(db, claim_id)?;
    commands::run_refusable(
        db,
        REJECT_CLAIM,
        request,
        PREPARE_CLAIMS,
        patient_id.as_deref(),
        |db, command_id| {
            let decision = PayerDecision {
                operation: REJECT_CLAIM,
                event: ClaimEvent::Rejected,
                words: PayerWords::of(code, text)?,
                appeal_due_on: None,
            };
            refuse(db, request, claim_id, &decision, command_id)
        },
    )
}

pub fn deny_claim(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    code: &str,
    text: &str,
    appeal_due_on: NaiveDate,
) -> Result<String, CommandError> {
    require_claim_permission(db, request, DENY_CLAIM, Permission::ClaimAdjudicate)?;
    let patient_id = patient_of_claim(db, claim_id)?;
    let office_ids = claim_offices(db, claim_id)?;
    commands::run_refusable_at_offices(
        db,
        DENY_CLAIM,
        request,
        Permission::ClaimAdjudicate,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| {
            let words = PayerWords::of(code, text)?;
            if appeal_due_on == no_date() {
                return Err(ClaimError::AppealDeadlineRequired);
            }
            let decision = PayerDecision {
                operation: DENY_CLAIM,
                event: ClaimEvent::Denied,
                words,
                appeal_due_on: Some(appeal_due_on),
            };
            refuse(db, request, claim_id, &decision, command_id)
        },
    )
}

pub fn post_insurance_receipt(
    db: &Db,
    request: &CommandRequest,
    receipt: &NewInsuranceReceipt,
) -> Result<String, CommandError> {
    require_claim_permission(
        db,
        request,
        POST_INSURANCE_RECEIPT,
        Permission::ClaimPostPayment,
    )?;
    let patient_id = match receipt.allocations.first() {
        Some(allocation) => patient_of_claim(db, allocation.claim_id)?,
        None => None,
    };
    let mut office_ids = receipts::posting_offices(
        db,
        Some(receipt.office_id),
        receipt
            .allocations
            .iter()
            .map(|allocation| allocation.procedure_id),
    )?;
    for allocation in receipt.allocations {
        office_ids.extend(claim_offices(db, allocation.claim_id)?);
    }
    office_ids.sort();
    office_ids.dedup();
    commands::run_refusable_at_offices(
        db,
        POST_INSURANCE_RECEIPT,
        request,
        Permission::ClaimPostPayment,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| post_insurance(db, request, receipt, command_id),
    )
}

pub fn post_recoupment(
    db: &Db,
    request: &CommandRequest,
    recoupment: &NewRecoupment,
) -> Result<RecoupmentPosted, CommandError> {
    require_claim_permission(db, request, POST_RECOUPMENT, Permission::ClaimPostPayment)?;
    let patient_id = patient_of_claim(db, recoupment.claim_id)?;
    let mut office_ids = receipts::posting_offices(db, None, [recoupment.procedure_id])?;
    if let Some(office_id) = recoupment::procedure_office(db, recoupment.procedure_id)? {
        office_ids.push(office_id);
    }
    office_ids.extend(claim_offices(db, recoupment.claim_id)?);
    office_ids.sort();
    office_ids.dedup();
    let recoupment_id = commands::run_refusable_at_offices(
        db,
        POST_RECOUPMENT,
        request,
        Permission::ClaimPostPayment,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| recoupment::recoup(db, request, recoupment, command_id),
    )?;
    let entry_id = recoupment::recoupment_entry_id(db, &recoupment_id)?;
    Ok(RecoupmentPosted {
        recoupment_id,
        entry_id,
    })
}

pub fn unpost_carrier_payment(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    require_claim_permission(
        db,
        request,
        UNPOST_CARRIER_PAYMENT,
        Permission::ClaimPostPayment,
    )?;
    let patient_id = patient_of_claim(db, claim_id)?;
    let office_ids = claim_offices(db, claim_id)?;
    commands::run_refusable_at_offices(
        db,
        UNPOST_CARRIER_PAYMENT,
        request,
        Permission::ClaimPostPayment,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| unpost::unpost(db, request, claim_id, reason, command_id),
    )
}

pub fn apply_carrier_payment(
    db: &Db,
    request: &CommandRequest,
    application: &NewCarrierApplication,
) -> Result<String, CommandError> {
    require_claim_permission(
        db,
        request,
        APPLY_CARRIER_PAYMENT,
        Permission::ClaimPostPayment,
    )?;
    let patient_id = match application.allocations.first() {
        Some(allocation) => patient_of_claim(db, allocation.claim_id)?,
        None => None,
    };
    let mut office_ids = receipts::posting_offices(
        db,
        Some(application.office_id),
        application
            .allocations
            .iter()
            .map(|allocation| allocation.procedure_id),
    )?;
    for allocation in application.allocations {
        office_ids.extend(claim_offices(db, allocation.claim_id)?);
    }
    office_ids.sort();
    office_ids.dedup();
    commands::run_refusable_at_offices(
        db,
        APPLY_CARRIER_PAYMENT,
        request,
        Permission::ClaimPostPayment,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| held_payment::apply(db, request, application, command_id),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimCreated {
    pub claim_id: String,
    pub predetermination_id: Option<String>,
    pub predetermination_number: Option<String>,
    pub predetermination_warnings: Vec<PredeterminationMismatch>,
}

pub fn create_patient_claim(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    coverage_id: &str,
    procedure_ids: &[&str],
    document_ids: &[&str],
) -> Result<String, CommandError> {
    match office_chart_of(db, patient_id)? {
        Some(chart_id) => create_claim_with_documents(
            db,
            request,
            &NewClaim {
                chart_id: &chart_id,
                coverage_id,
                procedure_ids,
            },
            document_ids,
        ),
        None => commands::run_refusable(db, CREATE_CLAIM, request, PREPARE_CLAIMS, None, |_, _| {
            Err::<String, _>(ClaimError::UnknownPatient)
        }),
    }
}

pub fn create_patient_claim_detail(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    coverage_id: &str,
    procedure_ids: &[&str],
    document_ids: &[&str],
) -> Result<ClaimCreated, CommandError> {
    let claim_id = create_patient_claim(
        db,
        request,
        patient_id,
        coverage_id,
        procedure_ids,
        document_ids,
    )?;
    claim_created_detail(db, claim_id)
}

fn claim_created_detail(db: &Db, claim_id: String) -> Result<ClaimCreated, CommandError> {
    let Some(claim) = load_claim(db, &claim_id)? else {
        return Ok(ClaimCreated {
            claim_id,
            predetermination_id: None,
            predetermination_number: None,
            predetermination_warnings: Vec::new(),
        });
    };
    let (predetermination_number, predetermination_warnings) =
        card::predetermination_link_and_warnings(db, &claim)?;
    Ok(ClaimCreated {
        claim_id,
        predetermination_id: claim.predetermination_id,
        predetermination_number,
        predetermination_warnings,
    })
}

pub fn post_eob(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
) -> Result<EobPosted, CommandError> {
    post_eob_with_override(db, request, eob, None, None)
}

pub fn post_eob_with_displacement(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    confirmed_displaced_cents: Option<i64>,
) -> Result<EobPosted, CommandError> {
    post_eob_with_override(db, request, eob, confirmed_displaced_cents, None)
}

pub fn post_eob_with_override(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    confirmed_displaced_cents: Option<i64>,
    balance_billing_override: Option<&str>,
) -> Result<EobPosted, CommandError> {
    commands::run_entry(db, request, None, |db| {
        require_eob_permissions(db, request, eob, balance_billing_override)
            .map_err(|failure| (POST_EOB, failure))
    })?;
    let patient_id = patient_of_claim(db, eob.claim_id)?;
    commands::run_entry(db, request, patient_id.as_deref(), |db| {
        let office_ids =
            claim_offices(db, eob.claim_id).map_err(|failure| (POST_EOB, failure.into()))?;
        for access in commands::accesses_at(Permission::ClaimAdjudicate, &office_ids) {
            commands::require_permission(db, request.user_id, &access)
                .map_err(|failure| (POST_EOB, failure))?;
        }
        if eob.lines.iter().map(|line| line.insurer_cents).sum::<i64>() > 0 {
            commands::require_permission(
                db,
                request.user_id,
                &Access {
                    permission: Permission::ClaimPostPayment,
                    office_id: Some(eob.office_id),
                },
            )
            .map_err(|failure| (POST_EOB, failure))?;
            for access in commands::accesses_at(Permission::ClaimPostPayment, &office_ids) {
                commands::require_permission(db, request.user_id, &access)
                    .map_err(|failure| (POST_EOB, failure))?;
            }
        }
        if balance_billing_override.is_some() {
            for access in commands::accesses_at(Permission::MoneyReverseAny, &office_ids) {
                commands::require_permission(db, request.user_id, &access)
                    .map_err(|failure| (POST_EOB, failure))?;
            }
        }
        post_eob_steps(
            db,
            request,
            eob,
            confirmed_displaced_cents,
            balance_billing_override,
        )
        .map_err(|failure| (POST_EOB, failure))
    })
}

fn require_claim_permission(
    db: &Db,
    request: &CommandRequest,
    operation: &'static str,
    permission: Permission,
) -> Result<(), CommandError> {
    commands::run_entry(db, request, None, |db| {
        commands::require_permission(
            db,
            request.user_id,
            &Access {
                permission,
                office_id: None,
            },
        )
        .map_err(|failure| (operation, failure))
    })
}

fn claim_offices(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<String>> {
    db.conn()
        .prepare(
            "SELECT DISTINCT procedure.office_id FROM claim_line \
             JOIN procedure ON procedure.id = claim_line.procedure_id \
             WHERE claim_line.claim_id = ?1 ORDER BY procedure.office_id",
        )?
        .query_map([claim_id], |row| row.get(0))?
        .collect()
}

fn require_eob_permissions(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    balance_billing_override: Option<&str>,
) -> Result<(), CommandError> {
    commands::require_permission(db, request.user_id, &CLOSE_CLAIMS)?;
    let paid_cents: i64 = eob.lines.iter().map(|line| line.insurer_cents).sum();
    if paid_cents > 0 {
        commands::require_permission(
            db,
            request.user_id,
            &Access {
                permission: Permission::ClaimPostPayment,
                office_id: None,
            },
        )?;
    }
    if balance_billing_override.is_some() {
        commands::require_permission(
            db,
            request.user_id,
            &Access {
                permission: Permission::MoneyReverseAny,
                office_id: None,
            },
        )?;
    }
    Ok(())
}

fn claim_target(claim_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: CLAIM_TABLE,
        id: claim_id,
    }
}

pub fn stored_claim(
    db: &Db,
    reader: &Reader,
    claim_id: &str,
) -> Result<Option<ClaimProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_CLAIM,
        VIEW_CLAIMS,
        claim_target(claim_id),
        |db| load_claim(db, claim_id),
    )
}

pub fn scrub_claim(
    db: &Db,
    reader: &Reader,
    claim_id: &str,
) -> Result<Option<(ClaimProjection, Vec<Problem>)>, CommandError> {
    commands::read(
        db,
        reader,
        "scrub_claim",
        VIEW_CLAIMS,
        claim_target(claim_id),
        |db| -> Result<Option<(ClaimProjection, Vec<Problem>)>, ClaimError> {
            let Some(claim) = load_claim(db, claim_id)? else {
                return Ok(None);
            };
            let problems = scrub(db, &claim)?;
            Ok(Some((claim, problems)))
        },
    )
}

pub fn replay_claim(
    db: &Db,
    reader: &Reader,
    claim_id: &str,
) -> Result<Option<ClaimProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_CLAIM,
        VIEW_CLAIMS,
        claim_target(claim_id),
        |db| chart_events::claim::replay(db, claim_id),
    )
}

pub fn patient_claims(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PatientClaims, CommandError> {
    commands::read(
        db,
        reader,
        PATIENT_CLAIMS,
        VIEW_CLAIMS,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| claims_of(db, reader.user_id, patient_id),
    )
}

pub fn attachable_documents(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Vec<AttachableDocument>, CommandError> {
    commands::read(
        db,
        reader,
        ATTACHABLE_DOCUMENTS,
        PREPARE_CLAIMS,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| card::attachable_of(db, patient_id),
    )
}

pub fn scrub(db: &Db, claim: &ClaimProjection) -> Result<Vec<Problem>, ClaimError> {
    let payload = current_payload(db, &claim.id)?;
    let lines = scrub_lines(db, &payload)?;
    let mut problems = Vec::new();
    for line in &lines {
        problems.extend(anatomy_problems(db, line)?);
        problems.extend(code_problem(db, line)?);
        if line.npi.is_none() {
            problems.push(line.problem(
                ProblemCode::NpiMissing,
                None,
                format!("The treating provider's NPI is missing for {}.", line.code),
                Vec::new(),
            ));
        }
    }
    problems.extend(attachment_problems(db, claim, &payload, &lines)?);
    problems.extend(identifier_problems(db, &payload)?);
    if let Some(overrun) = filing_limit_overrun(db, claim)? {
        problems.push(Problem {
            code: ProblemCode::FilingLimitPassed,
            severity: ProblemSeverity::Warning,
            line_number: None,
            procedure_id: None,
            field: None,
            message: format!(
                "The oldest service on this claim is {} days old, past the plan's {}-day filing limit.",
                overrun.days_old, overrun.limit_days
            ),
            suggested_codes: Vec::new(),
        });
    }
    Ok(problems)
}
