use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use prakari::charges::{self, ChargeError};
use prakari::close::CloseError;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::{month_day_text, parse_date};
use prakari::journal::{self, JournalError};
use prakari::membership::{self, MembershipError};
use prakari::payment_plans::{self, NewPaymentPlan, PaymentPlanError};
use prakari::receipts::{self, NewAllocation, NewPayment, ReceiptError, Tender};
use prakari::reports::DepositError;

use super::claims::claim_refusal;
use super::documents::document_refusal;
use super::hours::hours_failure;
use super::{ApiError, AppState, Authenticated, Params, dollars, payload_hash, refusal};
use crate::payload::{
    ApplyCreditRequest, ChargesPostedPayload, CloseBlockerPayload, CreditAppliedPayload,
    EndPaymentPlanRequest, EnrolMembershipRequest, EnrolledMembershipPayload,
    FamilyStatementPayload, LedgerPayload, PatientMembershipPayload, PaymentPlanIdPayload,
    PaymentTakenPayload, PostChargesRequest, RefundRequest, RefundedPayload,
    SetUpPaymentPlanRequest, TakePaymentRequest, UnappliedPayload, UnapplyRequest,
};
use crate::payload::{EntryReversedPayload, ReverseEntryRequest};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyStatementQuery {
    #[serde(default)]
    through: Option<String>,
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/patients/{patient_id}/ledger", get(read_ledger))
        .route(
            "/patients/{patient_id}/family-statement",
            get(read_family_statement),
        )
        .route("/patients/{patient_id}/membership", get(read_membership))
        .route(
            "/patients/{patient_id}/memberships",
            post(post_patient_membership),
        )
        .route("/patients/{patient_id}/charges", post(post_patient_charges))
        .route(
            "/patients/{patient_id}/receipts",
            post(post_patient_receipt),
        )
        .route(
            "/patients/{patient_id}/payment-plans",
            post(post_payment_plan),
        )
        .route("/payment-plans/{plan_id}/end", post(post_end_payment_plan))
        .route(
            "/patients/{patient_id}/credit/apply",
            post(post_apply_credit),
        )
        .route("/allocations/{allocation_id}/unapply", post(post_unapply))
        .route("/receipts/{receipt_id}/refund", post(post_refund))
        .route(
            "/journal-entries/{entry_id}/reverse",
            post(post_reverse_entry),
        )
}

pub(super) fn money_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden {
            permission: _permission,
        } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused {
            stored_command_id: _stored_command_id,
        } => refusal(
            "idempotency_key_reused",
            "That request was already sent with different details. Start it again.",
        ),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::OfflineClock(inner) => ApiError::internal(CommandError::OfflineClock(inner)),
        CommandError::Claim(inner) => claim_refusal(inner),
        CommandError::Charge(failure) => charge_refusal(failure),
        CommandError::Adjustment(inner) => ApiError::internal(CommandError::Adjustment(inner)),
        CommandError::Receipt(failure) => receipt_refusal(failure),
        CommandError::RecordBundle(inner) => ApiError::internal(CommandError::RecordBundle(inner)),
        CommandError::Journal(failure) => journal_refusal(failure),
        CommandError::Deposit(failure) => deposit_refusal(failure),
        CommandError::Close(failure) => close_refusal(failure),
        CommandError::PaymentPlan(failure) => payment_plan_refusal(failure),
        CommandError::Booking(inner) => ApiError::internal(CommandError::Booking(inner)),
        CommandError::Clinical(inner) => ApiError::internal(CommandError::Clinical(inner)),
        CommandError::Coverage(inner) => ApiError::internal(CommandError::Coverage(inner)),
        CommandError::Registration(inner) => ApiError::internal(CommandError::Registration(inner)),
        CommandError::Person(inner) => ApiError::internal(CommandError::Person(inner)),
        CommandError::Referral(inner) => ApiError::internal(CommandError::Referral(inner)),
        CommandError::Predetermination(inner) => {
            ApiError::internal(CommandError::Predetermination(inner))
        }
        CommandError::Verification(inner) => ApiError::internal(CommandError::Verification(inner)),
        CommandError::Accumulator(inner) => ApiError::internal(CommandError::Accumulator(inner)),
        CommandError::Prescription(inner) => ApiError::internal(CommandError::Prescription(inner)),
        CommandError::Document(inner) => document_refusal(inner),
        CommandError::Form(inner) => ApiError::internal(CommandError::Form(inner)),
        CommandError::Perio(inner) => ApiError::internal(CommandError::Perio(inner)),
        CommandError::Import(inner) => ApiError::internal(CommandError::Import(inner)),
        CommandError::Edition(inner) => ApiError::internal(CommandError::Edition(inner)),
        CommandError::FeeCatalog(inner) => ApiError::internal(CommandError::FeeCatalog(inner)),
        CommandError::GoodFaith(inner) => ApiError::internal(CommandError::GoodFaith(inner)),
        CommandError::Membership(failure) => membership_refusal(failure),
        CommandError::Messaging(inner) => ApiError::internal(CommandError::Messaging(inner)),
        CommandError::Zone(inner) => ApiError::internal(CommandError::Zone(inner)),
        CommandError::Credential(inner) => ApiError::internal(CommandError::Credential(inner)),
        CommandError::Access(inner) => ApiError::internal(CommandError::Access(inner)),
        CommandError::Setup(inner) => ApiError::internal(CommandError::Setup(inner)),
        CommandError::Hours(inner) => hours_failure(CommandError::Hours(inner)),
        CommandError::Breakglass(inner) => ApiError::internal(CommandError::Breakglass(inner)),
        CommandError::SecondFactor(inner) => ApiError::internal(CommandError::SecondFactor(inner)),
        CommandError::Session(inner) => ApiError::internal(CommandError::Session(inner)),
        CommandError::WaitlistPolicy(inner) => {
            ApiError::internal(CommandError::WaitlistPolicy(inner))
        }
        CommandError::OnlineIntake(inner) => ApiError::internal(CommandError::OnlineIntake(inner)),
        CommandError::ApiClient(inner) => ApiError::internal(CommandError::ApiClient(inner)),
        CommandError::ImagingBridge(inner) => {
            ApiError::internal(CommandError::ImagingBridge(inner))
        }
        CommandError::Integration(inner) => ApiError::internal(CommandError::Integration(inner)),
        CommandError::PracticePreference(inner) => {
            ApiError::internal(CommandError::PracticePreference(inner))
        }
        CommandError::WebStaging(inner) => ApiError::internal(CommandError::WebStaging(inner)),
        CommandError::RecallType(inner) => ApiError::internal(CommandError::RecallType(inner)),
        CommandError::Reliability(inner) => ApiError::internal(CommandError::Reliability(inner)),
        CommandError::PatientMerge(inner) => ApiError::internal(CommandError::PatientMerge(inner)),
        CommandError::Task(inner) => ApiError::internal(CommandError::Task(inner)),
        CommandError::Exception(inner) => ApiError::internal(CommandError::Exception(inner)),
        CommandError::SavedWorklist(inner) => {
            ApiError::internal(CommandError::SavedWorklist(inner))
        }
        CommandError::Workflow(inner) => ApiError::internal(CommandError::Workflow(inner)),
        CommandError::WorklistBatch(inner) => {
            ApiError::internal(CommandError::WorklistBatch(inner))
        }
        CommandError::Database(inner) => ApiError::internal(CommandError::Database(inner)),
        CommandError::FailureNotAudited { failure, audit } => {
            ApiError::internal(CommandError::FailureNotAudited { failure, audit })
        }
    }
}

pub(super) fn journal_refusal(failure: JournalError) -> ApiError {
    match failure {
        JournalError::UnknownEntry => ApiError::NotFound,
        JournalError::PeriodClosed { closed_through } => ApiError::Refused {
            code: "period_closed",
            message: format!(
                "The books are closed through {}, so nothing can be posted on or before that day.",
                month_day_text(closed_through)
            ),
            visit: None,
        },
        JournalError::BeforeCutover => refusal(
            "before_cutover",
            "This entry falls before the books start in Prakari, so it can't be posted.",
        ),
        JournalError::AlreadyReversed => {
            refusal("entry_already_reversed", "That entry was already reversed.")
        }
        JournalError::ReversalIsTerminal => refusal(
            "reversal_is_terminal",
            "A reversal cannot itself be reversed.",
        ),
        JournalError::EntryHasItsOwnState => refusal(
            "entry_has_its_own_state",
            "That entry belongs to a payment step with its own undo. Undo it from the payment.",
        ),
        JournalError::ReceiptRefunded => refusal(
            "receipt_refunded",
            "That payment was partly or wholly refunded, so it cannot be voided. The credit that remains can be refunded or applied.",
        ),
        JournalError::ClaimEntryBelongsToClaims => refusal(
            "claim_entry_belongs_to_claims",
            "That entry belongs to an insurance claim. Correct it from the claim, not from the patient's ledger.",
        ),
        JournalError::ClosedThroughInTheFuture => refusal(
            "closed_through_in_the_future",
            "The books cannot be closed through a day that has not happened yet.",
        ),
        JournalError::ClosedThroughMovesBackward => refusal(
            "closed_through_moves_backward",
            "The books are already closed past that day.",
        ),
        JournalError::Unbalanced {
            debit_cents,
            credit_cents,
        } => ApiError::internal(JournalError::Unbalanced {
            debit_cents,
            credit_cents,
        }),
        JournalError::UnknownPractice => ApiError::internal(JournalError::UnknownPractice),
        JournalError::NotPosted => ApiError::internal(JournalError::NotPosted),
        JournalError::AlreadyPosted => ApiError::internal(JournalError::AlreadyPosted),
        JournalError::UnknownAccount => ApiError::internal(JournalError::UnknownAccount),
        JournalError::UnknownOffice => ApiError::internal(JournalError::UnknownOffice),
        JournalError::UnknownChart => ApiError::internal(JournalError::UnknownChart),
        JournalError::ResponsiblePersonRequired => {
            ApiError::internal(JournalError::ResponsiblePersonRequired)
        }
        JournalError::Zone(inner) => ApiError::internal(JournalError::Zone(inner)),
        JournalError::Database(inner) => ApiError::internal(JournalError::Database(inner)),
    }
}

fn deposit_refusal(failure: DepositError) -> ApiError {
    match failure {
        DepositError::AmountNotPositive => {
            refusal("amount_not_positive", "Enter an amount above $0.00.")
        }
        DepositError::ExceedsUndeposited {
            undeposited_cents,
            deposit_cents,
        } => ApiError::Refused {
            code: "exceeds_undeposited",
            message: format!(
                "Only {} is waiting to be deposited, so {} cannot be deposited.",
                dollars(undeposited_cents),
                dollars(deposit_cents)
            ),
            visit: None,
        },
        DepositError::ReasonRequired {
            undeposited_cents,
            deposit_cents,
        } => ApiError::Refused {
            code: "deposit_reason_required",
            message: format!(
                "The deposit of {} differs from the {} waiting to be deposited. Enter a reason.",
                dollars(deposit_cents),
                dollars(undeposited_cents)
            ),
            visit: None,
        },
        DepositError::Receipt(inner) => ApiError::internal(DepositError::Receipt(inner)),
        DepositError::Journal(inner) => ApiError::internal(DepositError::Journal(inner)),
        DepositError::Database(inner) => ApiError::internal(DepositError::Database(inner)),
    }
}

fn close_refusal(failure: CloseError) -> ApiError {
    match failure {
        CloseError::Blocked(items) => ApiError::CloseBlocked {
            blockers: CloseBlockerPayload::grouped(&items),
        },
        CloseError::ReasonTooShort => refusal(
            "reason_too_short",
            "Enter a reason of at least 10 characters.",
        ),
        CloseError::NotClosed => refusal(
            "books_not_closed",
            "The books are not closed, so there is nothing to reopen.",
        ),
        CloseError::ReopenNotEarlier { closed_through } => ApiError::Refused {
            code: "reopen_not_earlier",
            message: format!(
                "The books are closed through {}. Pick an earlier date.",
                closed_through.format("%b %-d, %Y")
            ),
            visit: None,
        },
        CloseError::Journal(inner) => ApiError::internal(CloseError::Journal(inner)),
        CloseError::Receipt(inner) => ApiError::internal(CloseError::Receipt(inner)),
        CloseError::Zone(inner) => ApiError::internal(CloseError::Zone(inner)),
        CloseError::Database(inner) => ApiError::internal(CloseError::Database(inner)),
    }
}

fn payment_plan_refusal(failure: PaymentPlanError) -> ApiError {
    match failure {
        PaymentPlanError::UnknownPatient | PaymentPlanError::UnknownPlan => ApiError::NotFound,
        PaymentPlanError::AmountNotPositive => {
            refusal("amount_not_positive", "Enter amounts above $0.00.")
        }
        PaymentPlanError::NoInstallments => refusal(
            "plan_no_installments",
            "A plan needs at least one monthly payment.",
        ),
        PaymentPlanError::TooManyInstallments => refusal(
            "plan_too_many_installments",
            "A plan can have at most 120 monthly payments.",
        ),
        PaymentPlanError::DoesNotAddUp {
            total_cents,
            scheduled_cents,
        } => ApiError::Refused {
            code: "plan_does_not_add_up",
            message: format!(
                "The down payment and the monthly payments add up to {}, not {}.",
                dollars(scheduled_cents),
                dollars(total_cents)
            ),
            visit: None,
        },
        PaymentPlanError::FirstPaymentInThePast => refusal(
            "first_payment_in_the_past",
            "The first monthly payment cannot be before today.",
        ),
        PaymentPlanError::PlanAlreadyOpen => refusal(
            "plan_already_open",
            "This account already has a payment plan. End it first.",
        ),
        PaymentPlanError::PlanAlreadyEnded => {
            refusal("plan_already_ended", "This payment plan has already ended.")
        }
        PaymentPlanError::ReasonRequired => {
            refusal("reason_required", "Give a reason for ending the plan.")
        }
        PaymentPlanError::Zone(inner) => ApiError::internal(PaymentPlanError::Zone(inner)),
        PaymentPlanError::Database(inner) => ApiError::internal(PaymentPlanError::Database(inner)),
    }
}

fn charge_refusal(failure: ChargeError) -> ApiError {
    match failure {
        ChargeError::UnknownProcedure => ApiError::NotFound,
        ChargeError::NoFee => refusal(
            "no_fee",
            "This procedure has no fee. Set its fee before posting the charge.",
        ),
        ChargeError::ZeroFee => refusal(
            "zero_fee",
            "This procedure's fee is $0.00, so there is nothing to charge.",
        ),
        ChargeError::ProcedureAlreadyCharged => refusal(
            "procedure_already_charged",
            "This procedure has already been charged.",
        ),
        ChargeError::ProcedureEnteredInError => refusal(
            "procedure_entered_in_error",
            "This procedure was entered in error and cannot be charged.",
        ),
        ChargeError::ImportedChartPostsNoMoney => refusal(
            "imported_chart_posts_no_money",
            "This chart was imported, so it cannot post money.",
        ),
        ChargeError::NoOpenResponsibleParty => refusal(
            "no_open_responsible_party",
            "This patient has no responsible party. Add one before posting the charge.",
        ),
        ChargeError::MissingAccount { role } => {
            ApiError::internal(ChargeError::MissingAccount { role })
        }
        ChargeError::AmountOverflow => ApiError::internal(ChargeError::AmountOverflow),
        ChargeError::Journal(inner) => ApiError::internal(ChargeError::Journal(inner)),
        ChargeError::Database(inner) => ApiError::internal(ChargeError::Database(inner)),
    }
}

pub(super) fn receipt_refusal(failure: ReceiptError) -> ApiError {
    match failure {
        ReceiptError::UnknownReceipt
        | ReceiptError::UnknownAllocation
        | ReceiptError::UnknownPatient
        | ReceiptError::UnknownCharge
        | ReceiptError::UnknownOffice => ApiError::NotFound,
        ReceiptError::AmountNotPositive => {
            refusal("amount_not_positive", "Enter an amount above $0.00.")
        }
        ReceiptError::FinancingSourceRequired => {
            refusal("financing_source_required", "Name the financing company.")
        }
        ReceiptError::SourceNeedsFinancing => refusal(
            "source_needs_financing",
            "Only a financing payment names a financing company.",
        ),
        ReceiptError::AllocationExceedsOpenBalance {
            open_cents,
            allocated_cents,
            procedure_id: _procedure_id,
        } => ApiError::Refused {
            code: "allocation_exceeds_open_balance",
            message: format!(
                "That charge has only {} still owing, so {} cannot be applied to it.",
                dollars(open_cents),
                dollars(allocated_cents)
            ),
            visit: None,
        },
        ReceiptError::AllocationsExceedReceipt {
            receipt_cents,
            allocated_cents,
        } => ApiError::Refused {
            code: "allocations_exceed_receipt",
            message: format!(
                "The charges to pay add up to {}, more than the {} payment.",
                dollars(allocated_cents),
                dollars(receipt_cents)
            ),
            visit: None,
        },
        ReceiptError::AllocationExceedsAvailable {
            available_cents,
            allocated_cents,
        } => ApiError::Refused {
            code: "allocation_exceeds_available",
            message: format!(
                "Only {} of this payment is still available, so {} cannot be applied.",
                dollars(available_cents),
                dollars(allocated_cents)
            ),
            visit: None,
        },
        ReceiptError::DuplicateAllocationTarget => refusal(
            "duplicate_allocation_target",
            "List each charge to pay only once.",
        ),
        ReceiptError::ChargeNotPosted { code } => ApiError::Refused {
            code: "charge_not_posted",
            message: format!("Post the charge for {code} before applying a payment to it."),
            visit: None,
        },
        ReceiptError::ImportedChartPostsNoMoney => refusal(
            "imported_chart_posts_no_money",
            "This chart was imported, so it cannot post money.",
        ),
        ReceiptError::AllocationAlreadyReversed => refusal(
            "allocation_already_reversed",
            "That payment was already taken off the charge.",
        ),
        ReceiptError::ReasonRequired => refusal("reason_required", "Enter a reason."),
        ReceiptError::ReceiptReversed => {
            refusal("receipt_reversed", "That payment has been reversed.")
        }
        ReceiptError::RefundExceedsCredit {
            refundable_cents,
            requested_cents,
        } => ApiError::Refused {
            code: "refund_exceeds_credit",
            message: format!(
                "Only {} can be refunded, not {}.",
                dollars(refundable_cents),
                dollars(requested_cents)
            ),
            visit: None,
        },
        ReceiptError::NotAPatientReceipt => refusal(
            "not_a_patient_receipt",
            "Only a payment from the patient can be refunded.",
        ),
        ReceiptError::NothingToApply => refusal(
            "nothing_to_apply",
            "No credit can be applied to what this patient owes.",
        ),
        ReceiptError::NoAllocations => ApiError::internal(ReceiptError::NoAllocations),
        ReceiptError::MissingAccount { role } => {
            ApiError::internal(ReceiptError::MissingAccount { role })
        }
        ReceiptError::Zone(inner) => ApiError::internal(ReceiptError::Zone(inner)),
        ReceiptError::Journal(inner) => ApiError::internal(ReceiptError::Journal(inner)),
        ReceiptError::Database(inner) => ApiError::internal(ReceiptError::Database(inner)),
    }
}

fn membership_refusal(failure: MembershipError) -> ApiError {
    match failure {
        MembershipError::UnknownPatient
        | MembershipError::UnknownPlan
        | MembershipError::UnknownOffice => ApiError::NotFound,
        MembershipError::CoverageInForce => refusal(
            "coverage_in_force",
            "This patient has coverage in force. A membership plan is for a patient without insurance.",
        ),
        MembershipError::AlreadyRenewed {
            through: Some(through),
        } => ApiError::Refused {
            code: "membership_already_renewed",
            message: format!(
                "This membership is already renewed through {}.",
                through.format("%b %-d, %Y")
            ),
            visit: None,
        },
        MembershipError::AlreadyRenewed { through: None } => refusal(
            "membership_already_renewed",
            "This membership is already active.",
        ),
        MembershipError::NoFee { plan_name } => ApiError::Refused {
            code: "membership_no_fee",
            message: format!("Set the membership fee for {plan_name} first."),
            visit: None,
        },
        MembershipError::Clinical(inner) => ApiError::internal(MembershipError::Clinical(inner)),
        MembershipError::Charge(inner) => charge_refusal(inner),
        MembershipError::Zone(inner) => ApiError::internal(MembershipError::Zone(inner)),
        MembershipError::Database(inner) => ApiError::internal(MembershipError::Database(inner)),
    }
}

async fn read_ledger(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<LedgerPayload>, ApiError> {
    let ledger = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            receipts::patient_ledger(db, &reader, &patient_id).map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(LedgerPayload::from(ledger)))
}

async fn read_family_statement(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    Params(query): Params<FamilyStatementQuery>,
) -> Result<Json<FamilyStatementPayload>, ApiError> {
    let through = query
        .through
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let statement = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            receipts::family_statement(db, &reader, &patient_id, through).map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(FamilyStatementPayload::from(statement)))
}

async fn read_membership(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<PatientMembershipPayload>, ApiError> {
    let membership = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            membership::patient_membership(db, &reader, &patient_id).map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(PatientMembershipPayload::from(membership)))
}

async fn post_patient_membership(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<EnrolMembershipRequest>, JsonRejection>,
) -> Result<Json<EnrolledMembershipPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let enrolled = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            membership::enrol_membership(
                db,
                &request,
                &patient_id,
                &body.discount_plan_id,
                &body.office_id,
            )
            .map(EnrolledMembershipPayload::from)
            .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(enrolled))
}

async fn post_patient_charges(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<PostChargesRequest>, JsonRejection>,
) -> Result<Json<ChargesPostedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    if body.procedure_ids.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let user_id = caller.user_id;
    let posted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let procedure_ids: Vec<&str> = body.procedure_ids.iter().map(String::as_str).collect();
            charges::post_charges(db, &request, &patient_id, &procedure_ids)
                .map(|entry_ids| ChargesPostedPayload { entry_ids })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(posted))
}

async fn post_patient_receipt(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<TakePaymentRequest>, JsonRejection>,
) -> Result<Json<PaymentTakenPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let tender = Tender::parse(&body.tender).ok_or(ApiError::UnknownTender)?;
    let user_id = caller.user_id;
    let taken = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let allocations: Option<Vec<NewAllocation>> = body.allocations.as_ref().map(|listed| {
                listed
                    .iter()
                    .map(|allocation| NewAllocation {
                        procedure_id: &allocation.procedure_id,
                        amount_cents: allocation.amount_cents,
                    })
                    .collect()
            });
            receipts::take_payment(
                db,
                &request,
                &NewPayment {
                    patient_id: &patient_id,
                    tender,
                    source: body.source.as_deref(),
                    amount_cents: body.amount_cents,
                    allocations: allocations.as_deref(),
                },
            )
            .map(PaymentTakenPayload::from)
            .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(taken))
}

async fn post_payment_plan(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<SetUpPaymentPlanRequest>, JsonRejection>,
) -> Result<Json<PaymentPlanIdPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let first_monthly_on = parse_date(&body.first_monthly_on).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            payment_plans::set_up_payment_plan(
                db,
                &request,
                &NewPaymentPlan {
                    patient_id: &patient_id,
                    total_cents: body.total_cents,
                    down_cents: body.down_cents,
                    monthly_cents: body.monthly_cents,
                    monthly_count: body.monthly_count,
                    first_monthly_on,
                },
            )
            .map(|payment_plan_id| PaymentPlanIdPayload { payment_plan_id })
            .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(created))
}

async fn post_end_payment_plan(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(plan_id): Path<String>,
    body: Result<Json<EndPaymentPlanRequest>, JsonRejection>,
) -> Result<Json<PaymentPlanIdPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let ended = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&plan_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            payment_plans::end_payment_plan(db, &request, &plan_id, &body.reason)
                .map(|()| PaymentPlanIdPayload {
                    payment_plan_id: plan_id,
                })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(ended))
}

async fn post_apply_credit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<ApplyCreditRequest>, JsonRejection>,
) -> Result<Json<CreditAppliedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let applied = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            receipts::apply_credit(db, &request, &patient_id)
                .map(|applied_cents| CreditAppliedPayload { applied_cents })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(applied))
}

async fn post_unapply(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(allocation_id): Path<String>,
    body: Result<Json<UnapplyRequest>, JsonRejection>,
) -> Result<Json<UnappliedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let unapplied = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&allocation_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            receipts::unapply_allocation(db, &request, &allocation_id, &body.reason)
                .map(|entry_id| UnappliedPayload { entry_id })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(unapplied))
}

async fn post_refund(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(receipt_id): Path<String>,
    body: Result<Json<RefundRequest>, JsonRejection>,
) -> Result<Json<RefundedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let tender = Tender::parse(&body.tender).ok_or(ApiError::UnknownTender)?;
    let user_id = caller.user_id;
    let refunded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&receipt_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            receipts::refund_receipt(
                db,
                &request,
                &receipt_id,
                body.amount_cents,
                tender,
                &body.reason,
            )
            .map(|refund_id| RefundedPayload { refund_id })
            .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(refunded))
}

const REVERSE_DENIED: &str = "You are not allowed to reverse this entry.";

async fn post_reverse_entry(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(entry_id): Path<String>,
    body: Result<Json<ReverseEntryRequest>, JsonRejection>,
) -> Result<Json<EntryReversedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let reversed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&entry_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            journal::reverse_entry_today(db, &request, &entry_id)
                .map(|entry_id| EntryReversedPayload { entry_id })
                .map_err(|failure| match failure {
                    CommandError::Forbidden { .. } => ApiError::Denied(REVERSE_DENIED),
                    other => money_failure(other),
                })
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(reversed))
}

#[cfg(test)]
mod money_refusal_tests {
    use super::*;
    use crate::app::claims::claim_failure;
    use crate::app::coverage::predetermination_failure;
    use axum::body::to_bytes;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use prakari::claims::{ClaimError, Problem, ProblemCode, ProblemSeverity};
    use prakari::clinical::ClinicalError;
    use prakari::dates::parse_date;
    use prakari::predeterminations::PredeterminationError;
    use serde_json::Value;

    fn cases() -> Vec<(CommandError, &'static str, &'static str)> {
        let receipt = CommandError::Receipt;
        let charge = CommandError::Charge;
        let claim = CommandError::Claim;
        vec![
            (
                CommandError::Journal(JournalError::BeforeCutover),
                "before_cutover",
                "This entry falls before the books start in Prakari, so it can't be posted.",
            ),
            (
                claim(ClaimError::Chart(ClinicalError::ImportedChartIsReadOnly)),
                "imported_chart_is_read_only",
                "This chart was imported, so it cannot be changed.",
            ),
            (
                CommandError::IdempotencyKeyReused {
                    stored_command_id: String::new(),
                },
                "idempotency_key_reused",
                "That request was already sent with different details. Start it again.",
            ),
            (
                CommandError::Journal(JournalError::PeriodClosed {
                    closed_through: parse_date("2026-11-10").unwrap(),
                }),
                "period_closed",
                "The books are closed through Nov 10, so nothing can be posted on or before that day.",
            ),
            (
                charge(ChargeError::NoFee),
                "no_fee",
                "This procedure has no fee. Set its fee before posting the charge.",
            ),
            (
                charge(ChargeError::ZeroFee),
                "zero_fee",
                "This procedure's fee is $0.00, so there is nothing to charge.",
            ),
            (
                charge(ChargeError::ProcedureAlreadyCharged),
                "procedure_already_charged",
                "This procedure has already been charged.",
            ),
            (
                charge(ChargeError::ProcedureEnteredInError),
                "procedure_entered_in_error",
                "This procedure was entered in error and cannot be charged.",
            ),
            (
                charge(ChargeError::ImportedChartPostsNoMoney),
                "imported_chart_posts_no_money",
                "This chart was imported, so it cannot post money.",
            ),
            (
                charge(ChargeError::NoOpenResponsibleParty),
                "no_open_responsible_party",
                "This patient has no responsible party. Add one before posting the charge.",
            ),
            (
                receipt(ReceiptError::AmountNotPositive),
                "amount_not_positive",
                "Enter an amount above $0.00.",
            ),
            (
                receipt(ReceiptError::FinancingSourceRequired),
                "financing_source_required",
                "Name the financing company.",
            ),
            (
                receipt(ReceiptError::SourceNeedsFinancing),
                "source_needs_financing",
                "Only a financing payment names a financing company.",
            ),
            (
                receipt(ReceiptError::AllocationExceedsOpenBalance {
                    procedure_id: String::new(),
                    open_cents: 12_050,
                    allocated_cents: 12_051,
                }),
                "allocation_exceeds_open_balance",
                "That charge has only $120.50 still owing, so $120.51 cannot be applied to it.",
            ),
            (
                receipt(ReceiptError::AllocationsExceedReceipt {
                    receipt_cents: 10_000,
                    allocated_cents: 10_100,
                }),
                "allocations_exceed_receipt",
                "The charges to pay add up to $101.00, more than the $100.00 payment.",
            ),
            (
                receipt(ReceiptError::AllocationExceedsAvailable {
                    available_cents: 4_000,
                    allocated_cents: 4_005,
                }),
                "allocation_exceeds_available",
                "Only $40.00 of this payment is still available, so $40.05 cannot be applied.",
            ),
            (
                receipt(ReceiptError::DuplicateAllocationTarget),
                "duplicate_allocation_target",
                "List each charge to pay only once.",
            ),
            (
                receipt(ReceiptError::ChargeNotPosted {
                    code: "D1110".to_string(),
                }),
                "charge_not_posted",
                "Post the charge for D1110 before posting this EOB",
            ),
            (
                receipt(ReceiptError::ImportedChartPostsNoMoney),
                "imported_chart_posts_no_money",
                "This chart was imported, so it cannot post money.",
            ),
            (
                receipt(ReceiptError::AllocationAlreadyReversed),
                "allocation_already_reversed",
                "That payment was already taken off the charge.",
            ),
            (
                receipt(ReceiptError::ReasonRequired),
                "reason_required",
                "Enter a reason.",
            ),
            (
                receipt(ReceiptError::ReceiptReversed),
                "receipt_reversed",
                "That payment has been reversed.",
            ),
            (
                receipt(ReceiptError::RefundExceedsCredit {
                    refundable_cents: 73_250,
                    requested_cents: 73_251,
                }),
                "refund_exceeds_credit",
                "Only $732.50 can be refunded, not $732.51.",
            ),
            (
                receipt(ReceiptError::NotAPatientReceipt),
                "not_a_patient_receipt",
                "Only a payment from the patient can be refunded.",
            ),
            (
                claim(ClaimError::ProcedureOnActiveClaim),
                "procedure_on_active_claim",
                "That procedure is already on an open claim.",
            ),
            (
                claim(ClaimError::ProcedureEnteredInError),
                "procedure_entered_in_error",
                "That procedure was entered in error and cannot be claimed.",
            ),
            (
                claim(ClaimError::ProcedureNotCompleted),
                "procedure_not_completed",
                "Complete the procedure before claiming it.",
            ),
            (
                claim(ClaimError::ProcedureHasNoFee),
                "procedure_has_no_fee",
                "Set a fee on that procedure before claiming it.",
            ),
            (
                claim(ClaimError::CoverageNotInForce),
                "coverage_not_in_force",
                "That coverage is not in force. Choose another coverage or check its dates.",
            ),
            (
                claim(ClaimError::NoAllowedFee),
                "no_allowed_fee",
                "The carrier's allowed fees have no fee for that procedure. Add one before claiming it.",
            ),
            (
                claim(ClaimError::AlreadySubmitted),
                "claim_already_submitted",
                "This claim has already been submitted.",
            ),
            (
                claim(ClaimError::NotSubmitted),
                "claim_not_submitted",
                "Submit the claim before posting its EOB or closing it.",
            ),
            (
                claim(ClaimError::AlreadyAdjudicated),
                "claim_already_adjudicated",
                "This claim already has its EOB posted.",
            ),
            (
                claim(ClaimError::AlreadyRejected),
                "claim_already_rejected",
                "The payer rejected this claim. Replace it or close it.",
            ),
            (
                claim(ClaimError::AlreadyDenied),
                "claim_already_denied",
                "The payer denied this claim.",
            ),
            (
                claim(ClaimError::NotRefused),
                "claim_not_refused",
                "Only a claim the payer rejected or denied can be replaced.",
            ),
            (
                claim(ClaimError::LinkedClaim),
                "claim_is_linked",
                "This claim is linked to another claim, so it cannot be discarded. Close it instead.",
            ),
            (
                claim(ClaimError::RefusalCodeRequired),
                "refusal_code_required",
                "Enter the payer's code.",
            ),
            (
                claim(ClaimError::RefusalTextRequired),
                "refusal_text_required",
                "Enter the payer's reason.",
            ),
            (
                claim(ClaimError::AppealDeadlineRequired),
                "appeal_deadline_required",
                "Enter the appeal deadline.",
            ),
            (
                claim(ClaimError::AlreadyClosed),
                "claim_already_closed",
                "This claim is closed.",
            ),
            (
                claim(ClaimError::AlreadyDiscarded),
                "claim_already_discarded",
                "This claim was discarded.",
            ),
            (
                claim(ClaimError::ScrubFailed {
                    problems: vec![
                        Problem {
                            code: ProblemCode::ToothMissing,
                            severity: ProblemSeverity::Error,
                            line_number: Some(1),
                            procedure_id: None,
                            field: None,
                            message: "DEMO-CRN needs a tooth number.".to_string(),
                            suggested_codes: Vec::new(),
                        },
                        Problem {
                            code: ProblemCode::FilingLimitPassed,
                            severity: ProblemSeverity::Warning,
                            line_number: None,
                            procedure_id: None,
                            field: None,
                            message: "The oldest service on this claim is 197 days old, past the plan's 90-day filing limit.".to_string(),
                            suggested_codes: Vec::new(),
                        },
                    ],
                }),
                "claim_scrub_failed",
                "This claim cannot be submitted yet. DEMO-CRN needs a tooth number. The oldest service on this claim is 197 days old, past the plan's 90-day filing limit.",
            ),
            (
                claim(ClaimError::EobAmountNegative),
                "eob_amount_negative",
                "EOB amounts cannot be negative.",
            ),
            (
                claim(ClaimError::EobLinesDoNotMatchClaim),
                "eob_lines_do_not_match_claim",
                "The EOB needs exactly one line for each procedure on the claim.",
            ),
            (
                claim(ClaimError::EobChangesNothing),
                "eob_changes_nothing",
                "This EOB moves no money, so it would change nothing. Enter what the payer paid or wrote off, enter the rest as the patient's share, or close the claim.",
            ),
            (
                claim(ClaimError::EobDoesNotBalance {
                    procedure_id: String::new(),
                    code: "D2740".to_string(),
                    fee_cents: 35_000,
                    accounted_cents: 34_999,
                }),
                "eob_does_not_balance",
                "D2740: write-off, paid and patient add up to $349.99 but the fee is $350.00",
            ),
            (
                claim(ClaimError::EobAllowedBelowPaid {
                    procedure_id: String::new(),
                    code: "D2740".to_string(),
                    allowed_cents: 40_404,
                    paid_cents: 110_270,
                }),
                "eob_allowed_below_paid",
                "Line D2740: the allowed amount ($404.04) cannot be less than the amount paid ($1102.70).",
            ),
            (
                claim(ClaimError::ProcedureNotOnClaim),
                "procedure_not_on_claim",
                "That procedure is not on this claim.",
            ),
            (
                claim(ClaimError::RecoupmentReasonCodeEmpty),
                "recoupment_reason_code_empty",
                "Enter a reason code or leave it blank.",
            ),
            (
                claim(ClaimError::RecoupmentExceedsPaid {
                    recoupable_cents: 59_000,
                    requested_cents: 59_001,
                }),
                "recoupment_exceeds_paid",
                "Only $590.00 paid on this claim line can be recouped, so $590.01 cannot be posted.",
            ),
            (
                CommandError::Deposit(DepositError::AmountNotPositive),
                "amount_not_positive",
                "Enter an amount above $0.00.",
            ),
            (
                CommandError::Deposit(DepositError::ExceedsUndeposited {
                    undeposited_cents: 16_500,
                    deposit_cents: 16_501,
                }),
                "exceeds_undeposited",
                "Only $165.00 is waiting to be deposited, so $165.01 cannot be deposited.",
            ),
            (
                CommandError::Deposit(DepositError::ExceedsUndeposited {
                    undeposited_cents: -50,
                    deposit_cents: 100,
                }),
                "exceeds_undeposited",
                "Only -$0.50 is waiting to be deposited, so $1.00 cannot be deposited.",
            ),
            (
                CommandError::Deposit(DepositError::ReasonRequired {
                    undeposited_cents: 16_500,
                    deposit_cents: 10_000,
                }),
                "deposit_reason_required",
                "The deposit of $100.00 differs from the $165.00 waiting to be deposited. Enter a reason.",
            ),
            (
                CommandError::Journal(JournalError::AlreadyReversed),
                "entry_already_reversed",
                "That entry was already reversed.",
            ),
            (
                CommandError::Journal(JournalError::ReversalIsTerminal),
                "reversal_is_terminal",
                "A reversal cannot itself be reversed.",
            ),
            (
                CommandError::Journal(JournalError::EntryHasItsOwnState),
                "entry_has_its_own_state",
                "That entry belongs to a payment step with its own undo. Undo it from the payment.",
            ),
            (
                CommandError::Journal(JournalError::ReceiptRefunded),
                "receipt_refunded",
                "That payment was partly or wholly refunded, so it cannot be voided. The credit that remains can be refunded or applied.",
            ),
            (
                CommandError::Journal(JournalError::ClaimEntryBelongsToClaims),
                "claim_entry_belongs_to_claims",
                "That entry belongs to an insurance claim. Correct it from the claim, not from the patient's ledger.",
            ),
            (
                CommandError::Journal(JournalError::ClosedThroughInTheFuture),
                "closed_through_in_the_future",
                "The books cannot be closed through a day that has not happened yet.",
            ),
            (
                CommandError::Journal(JournalError::ClosedThroughMovesBackward),
                "closed_through_moves_backward",
                "The books are already closed past that day.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::AmountNotPositive),
                "amount_not_positive",
                "Enter amounts above $0.00.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::NoInstallments),
                "plan_no_installments",
                "A plan needs at least one monthly payment.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::TooManyInstallments),
                "plan_too_many_installments",
                "A plan can have at most 120 monthly payments.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::DoesNotAddUp {
                    total_cents: 580_000,
                    scheduled_cents: 560_000,
                }),
                "plan_does_not_add_up",
                "The down payment and the monthly payments add up to $5600.00, not $5800.00.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::FirstPaymentInThePast),
                "first_payment_in_the_past",
                "The first monthly payment cannot be before today.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::PlanAlreadyOpen),
                "plan_already_open",
                "This account already has a payment plan. End it first.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::PlanAlreadyEnded),
                "plan_already_ended",
                "This payment plan has already ended.",
            ),
            (
                CommandError::PaymentPlan(PaymentPlanError::ReasonRequired),
                "reason_required",
                "Give a reason for ending the plan.",
            ),
            (
                CommandError::Membership(MembershipError::CoverageInForce),
                "coverage_in_force",
                "This patient has coverage in force. A membership plan is for a patient without insurance.",
            ),
            (
                CommandError::Membership(MembershipError::AlreadyRenewed {
                    through: Some(parse_date("2028-11-24").unwrap()),
                }),
                "membership_already_renewed",
                "This membership is already renewed through Nov 24, 2028.",
            ),
            (
                CommandError::Membership(MembershipError::AlreadyRenewed { through: None }),
                "membership_already_renewed",
                "This membership is already active.",
            ),
            (
                CommandError::Membership(MembershipError::NoFee {
                    plan_name: "Smile Club".to_string(),
                }),
                "membership_no_fee",
                "Set the membership fee for Smile Club first.",
            ),
        ]
    }

    #[test]
    fn dollars_prints_a_negative_amount_with_the_sign_before_the_dollar_sign() {
        assert_eq!(dollars(-50), "-$0.50");
        assert_eq!(dollars(-12_345), "-$123.45");
        assert_eq!(dollars(0), "$0.00");
        assert_eq!(dollars(5), "$0.05");
        assert_eq!(dollars(73_250), "$732.50");
        assert_eq!(dollars(i64::MIN), "-$92233720368547758.08");
    }

    async fn body_of(failure: CommandError) -> (StatusCode, Value) {
        let error = match failure {
            CommandError::Claim(inner) => claim_failure(CommandError::Claim(inner)),
            CommandError::Receipt(ReceiptError::ChargeNotPosted { code }) => {
                claim_failure(CommandError::Receipt(ReceiptError::ChargeNotPosted {
                    code,
                }))
            }
            other => money_failure(other),
        };
        let response = error.into_response();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn every_money_and_claim_refusal_returns_its_code_and_exact_staff_sentence() {
        for (failure, code, message) in cases() {
            let (status, body) = body_of(failure).await;
            assert_eq!(status, StatusCode::CONFLICT, "{code}");
            assert_eq!(body["error"], code);
            assert_eq!(body["message"], message, "{code}");
            assert_ne!(body["message"], code);
        }
    }

    #[tokio::test]
    async fn no_money_or_claim_refusal_is_a_bare_code() {
        for (failure, code, sentence) in cases() {
            let (status, body) = body_of(failure).await;
            assert_eq!(status, StatusCode::CONFLICT, "{code}");
            let message = body["message"].as_str().unwrap_or("");
            assert!(message.len() > 10, "{code} has no sentence");
            assert_ne!(message, code);
            assert_eq!(message, sentence, "{code}");
        }
    }

    #[tokio::test]
    async fn a_payment_on_an_unposted_charge_says_to_post_the_charge_before_applying_it() {
        let response = money_failure(CommandError::Receipt(ReceiptError::ChargeNotPosted {
            code: "D1110".to_string(),
        }))
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], "charge_not_posted");
        assert_eq!(
            body["message"],
            "Post the charge for D1110 before applying a payment to it."
        );
    }

    #[tokio::test]
    async fn the_period_closed_sentence_names_the_books_own_closed_through_date() {
        let (_, body) = body_of(CommandError::Journal(JournalError::PeriodClosed {
            closed_through: parse_date("2027-01-02").unwrap(),
        }))
        .await;
        assert_eq!(
            body["message"],
            "The books are closed through Jan 2, so nothing can be posted on or before that day."
        );
    }

    #[tokio::test]
    async fn every_predetermination_refusal_returns_its_code_and_exact_staff_sentence() {
        let cases = [
            (
                PredeterminationError::CoverageNotInForce,
                "coverage_not_in_force",
                "That coverage is not in force. Choose another coverage or check its dates.",
            ),
            (
                PredeterminationError::NumberMissing,
                "predetermination_number_missing",
                "Enter the number the carrier gave this predetermination.",
            ),
            (
                PredeterminationError::AmountNegative,
                "predetermination_amount_negative",
                "The approved amount cannot be less than zero.",
            ),
            (
                PredeterminationError::NoItems,
                "predetermination_no_items",
                "Choose at least one planned item.",
            ),
            (
                PredeterminationError::ItemNotOnCurrentPlan,
                "item_not_on_current_plan",
                "Every item must be on this chart's current treatment plan.",
            ),
            (
                PredeterminationError::ItemCompleted,
                "item_already_completed",
                "A completed item cannot be part of a predetermination.",
            ),
            (
                PredeterminationError::NarrativeMissing,
                "predetermination_narrative_missing",
                "Write the narrative that goes with the request.",
            ),
            (
                PredeterminationError::ItemHasNoFee,
                "predetermination_item_no_fee",
                "A plan item with no fee cannot be sent for predetermination. Set its fee first.",
            ),
            (
                PredeterminationError::TotalsMismatch,
                "predetermination_totals_mismatch",
                "The item amounts must add up to the predetermination totals.",
            ),
            (
                PredeterminationError::ItemsMismatch,
                "predetermination_items_mismatch",
                "Provide exactly one structured response line for each covered plan item.",
            ),
            (
                PredeterminationError::CoinsuranceInvalid,
                "predetermination_coinsurance_invalid",
                "Coinsurance must be between 0 and 100 percent.",
            ),
        ];
        for (failure, code, message) in cases {
            let response =
                predetermination_failure(CommandError::Predetermination(failure)).into_response();
            assert_eq!(response.status(), StatusCode::CONFLICT, "{code}");
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"], code);
            assert_eq!(body["message"], message, "{code}");
        }
    }

    #[tokio::test]
    async fn unknown_patient_and_unknown_coverage_are_not_found_with_their_codes() {
        let patient = predetermination_failure(CommandError::Predetermination(
            PredeterminationError::UnknownPatient,
        ))
        .into_response();
        assert_eq!(patient.status(), StatusCode::NOT_FOUND);
        let coverage = predetermination_failure(CommandError::Predetermination(
            PredeterminationError::UnknownCoverage,
        ))
        .into_response();
        assert_eq!(coverage.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(coverage.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], "unknown_coverage");
        let document = predetermination_failure(CommandError::Predetermination(
            PredeterminationError::UnknownDocument,
        ))
        .into_response();
        assert_eq!(document.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(document.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], "unknown_document");
    }

    #[tokio::test]
    async fn unknown_payment_plan_and_patient_are_not_found() {
        for failure in [
            PaymentPlanError::UnknownPatient,
            PaymentPlanError::UnknownPlan,
        ] {
            let response = money_failure(CommandError::PaymentPlan(failure)).into_response();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
    }
}
