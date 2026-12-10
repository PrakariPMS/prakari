use std::collections::{BTreeMap, BTreeSet};

use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;

const MISSING: &str = "01JD00000000000000000099ZZ";
const MALFORMED: &str = "not-an-id";
const AUDIT_TABLE: &str = "audit_event";
const FIRST_FIXTURE_USER: u64 = 8_000_000;
const BREAKGLASS_OPENER: u64 = 7_999_999;
const PLAN_CREATOR: u64 = 7_999_998;
const WAITLIST_CREATOR: u64 = 7_999_995;
const IMPLIED_PERMISSIONS: [(&str, &str); 1] = [("money.reverse_own", "money.reverse_any")];
const HTTP_METHODS: [&str; 5] = ["get", "post", "put", "delete", "patch"];

struct Route {
    method: &'static str,
    path: &'static str,
    needs: &'static [&'static str],
    body: Option<fn(&str) -> Value>,
}

struct Exemption {
    method: &'static str,
    path: &'static str,
    reason: &'static str,
}

const OFFICE_SCOPING_BELONGS_TO_PK_350: &str = "every fixture caller holds its roles at every office; a caller scoped to another office is PK-350's subject";

const EXEMPTIONS: &[Exemption] = &[Exemption {
    method: "GET",
    path: "/reports/{name}",
    reason: "the slot is a catalog name, not a stored id, and this harness expects 403 with a denied row, but a hidden report answers 404 with a denied row and an unknown name the same 404 with none, tested in reports.rs (PK-534d)",
}];

fn charges_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "procedure_ids": [MISSING] })
}

fn receipt_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "tender": "cash", "amount_cents": 100 })
}

fn payment_plan_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "total_cents": 580_000,
        "down_cents": 100_000,
        "monthly_cents": 20_000,
        "monthly_count": 24,
        "first_monthly_on": "2027-01-15",
    })
}

fn end_payment_plan_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "reason": "Paid in full" })
}

fn apply_credit_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn waitlist_action_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn workflow_version_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "spec": {
            "trigger": { "kind": "domain_event", "event_types": ["task.created"] },
            "criteria": { "all": [] },
            "actions": [
                {
                    "kind": "in_app_alert",
                    "severity": "fyi",
                    "title": "Leak check",
                    "body": "Leak check body"
                }
            ]
        }
    })
}

fn workflow_rollback_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "target_version_number": 1 })
}

fn workflow_approval_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "approve": false, "note": "Reject" })
}

fn accept_web_intake_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "starts_local": "2026-11-12T09:00:00",
        "minutes": 60,
        "operatory_id": MISSING,
    })
}

fn process_web_submission_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "resolution": {
            "action": "match_person",
            "person_id": MISSING,
        },
    })
}

fn decline_web_submission_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "reason": "Spam submission",
    })
}

fn assign_task_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn snooze_task_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "snoozed_until": "2027-01-15" })
}

fn reopen_task_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn complete_task_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "completion_note": "Done" })
}

fn update_saved_worklist_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "name": "Renamed Worklist" })
}

fn retire_saved_worklist_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn cancel_task_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "reason": "No longer needed" })
}

fn waive_fee_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "reason": "Manager waiver" })
}

fn reliability_excuse_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "excused": true,
        "reason": "Medical emergency",
    })
}

fn collect_deposit_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "amount_cents": 20000, "method": "card" })
}

fn unapply_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "reason": "wrong charge" })
}

fn refund_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "tender": "cash", "amount_cents": 100, "reason": "refund" })
}

fn reverse_entry_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn claim_action_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn reject_claim_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "code": "A7", "text": "Subscriber id does not match" })
}

fn deny_claim_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "code": "CO-16",
        "text": "Documentation not submitted",
        "appeal_due_on": "2026-12-15",
    })
}

fn create_claim_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "coverage_id": MISSING, "procedure_ids": [MISSING] })
}

fn attach_claim_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "document_ids": [MISSING] })
}

fn eob_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "office_id": MISSING,
        "method": "check",
        "lines": [{
            "procedure_id": MISSING,
            "allowed_cents": 100,
            "write_off_cents": 0,
            "paid_cents": 100,
            "patient_cents": 0,
        }],
    })
}

fn recoupment_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "procedure_id": MISSING,
        "amount_cents": 100,
        "method": "check",
        "reason": "Duplicate payment recoupment",
    })
}

fn unpost_payment_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "reason": "Posted to the wrong patient",
    })
}

fn breakglass_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "reason_code": "emergency_care",
        "reason_text": "patient collapsed at the front desk",
    })
}

fn review_use_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "outcome": "reviewed", "note": null })
}

fn file_signed_form_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "relative_path": "folder/hipaa.pdf",
        "form_type": "hipaa_acknowledgment",
        "signer_name": "Marisol Vega",
        "signed_on": "2026-11-24",
    })
}

fn hipaa_refusal_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "reason": "patient_refused",
        "note": "Patient declined after review",
        "signed_on": "2026-11-24",
    })
}

fn outgoing_referral_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "recipient_provider_id": MISSING,
        "referring_provider_id": MISSING,
        "tooth": "19",
        "reason": "Root canal therapy",
        "urgency": "urgent",
    })
}

fn referral_status_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "status": "scheduled",
    })
}

fn specialist_report_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "completed_on": "2026-11-25",
        "report_summary": "Root canal completed",
    })
}

fn incoming_referral_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "referring_provider_id": MISSING,
        "reason": "Implant consultation",
    })
}

fn consult_report_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "summary": "Consult complete; patient is a candidate for implant",
    })
}

fn srp_decision_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "quadrant": "UR",
        "decision": "accepted",
    })
}

fn surface_recession_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "tooth": 3,
        "surface": "facial",
        "max_recession_mm": 2,
    })
}

fn undo_review_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn user_action_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn session_action_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn set_fee_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "procedure_code_id": MISSING,
        "effective_from": "2026-07-01",
        "amount_cents": 116000,
    })
}

fn coverage_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "insurance_plan_id": MISSING,
        "subscriber_person_id": MISSING,
        "subscriber_relationship": "self",
        "ordinal": "primary",
        "effective_from": "2026-01-01",
    })
}

fn scan_card_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "relative_path": "folder/card.png",
        "side": "front",
        "insurance_plan_id": MISSING,
        "subscriber_person_id": MISSING,
        "subscriber_relationship": "self",
        "ordinal": "primary",
        "effective_from": "2026-01-01",
    })
}

fn details_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "interpreter_needed": false })
}

fn provider_of_record_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "provider_id": null })
}

fn follow_up_owner_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "user_id": null })
}

fn referral_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "referral_source_id": null })
}

fn outreach_stop_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "reason": "moved" })
}

fn communication_preference_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "preferred_channel": "text",
        "allow_voicemail": false,
    })
}

fn marketing_consent_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "opted_out": true })
}

fn marketing_message_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "channel": "text" })
}

fn recall_contact_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "outcome": "will_call" })
}

fn lab_case_try_in_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "appointment_id": MISSING })
}

fn lab_case_contact_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "appointment_id": MISSING, "outcome": "told" })
}

fn recall_plan_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "interval_months": 6, "kind": "prophy", "restart": false })
}

fn check_prescription_body(_key: &str) -> Value {
    json!({ "drug_name": "Amoxicillin" })
}

fn write_prescription_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "drug_name": "Amoxicillin",
        "strength": "500 mg",
        "directions": "Take 1 capsule three times daily for 7 days",
        "quantity": "21 capsules",
        "refills": 0,
    })
}

fn annotate_prescription_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "note": "Pharmacy confirmed receipt" })
}

fn verification_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "outcome": "benefits_confirmed",
        "verified_on": "2026-01-01",
        "terminated_on": null,
        "source": "phone",
        "reference": null,
    })
}

fn accumulator_correction_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "scope": "patient",
        "used_cents": 10_000,
        "source": "EOB #100",
    })
}

fn predetermination_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "coverage_id": MISSING,
        "plan_item_ids": [MISSING],
        "number": "123456",
        "approved_cents": 94400,
        "expires_on": "2027-05-11",
    })
}

fn predetermination_request_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "coverage_id": MISSING,
        "plan_item_ids": [MISSING],
        "document_ids": [],
        "narrative": "Bridge replacing tooth 13.",
    })
}

fn undo_body(_: &str) -> Value {
    json!({ "event_id": MISSING })
}

fn reschedule_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "starts_local": "2026-11-12T09:00:00",
        "minutes": 30,
        "operatory_id": MISSING,
        "provider_id": MISSING,
    })
}

fn shift_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "minutes": 25 })
}

fn give_good_faith_estimate_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn enrol_membership_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "discount_plan_id": MISSING,
        "office_id": MISSING,
    })
}

fn rebook_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "starts_local": "2026-11-12T09:00:00",
        "minutes": 30,
        "operatory_id": MISSING,
        "provider_id": MISSING,
    })
}

fn show_primary_teeth_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "set_show_primary_teeth", "show": true }]),
    )
}

fn no_known_allergies_body(key: &str) -> Value {
    chart_commands(key, json!([{ "command": "no_known_allergies" }]))
}

fn review_history_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "review_history", "lists": ["allergy"] }]),
    )
}

fn acknowledge_history_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "acknowledge_history", "signer_name": "Alex Rivera" }]),
    )
}

fn record_history_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "record_history", "kind": "problem", "name": "asthma", "detail": null }]),
    )
}

fn premed_taken_body(key: &str) -> Value {
    chart_commands(key, json!([{ "command": "premed_taken" }]))
}

fn first_note_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "add_note_revision", "body": "Patient tolerated treatment well." }]),
    )
}

fn register_document_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{
            "command": "register_document",
            "relative_path": "01JD00000000000000000099ZZ/scan.png",
            "kind": "scan",
            "teeth": [],
            "procedure_id": "01JD00000000000000000099ZZ",
            "provider_id": "01JD00000000000000000099ZZ",
        }]),
    )
}

fn plan_items_body(key: &str) -> Value {
    chart_commands(key, json!([{ "command": "plan_items", "items": [] }]))
}

fn set_plan_phase_target_body(key: &str) -> Value {
    chart_commands(
        key,
        json!([{ "command": "set_plan_phase_target", "phase": 1, "target_on": "2027-01-15" }]),
    )
}

fn close_office_day_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "on": "2099-01-01", "name": "Staff training" })
}

fn office_billing_config_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "billing_npi": "1234567890", "tax_id": "12-3456789" })
}

fn chart_commands(key: &str, commands: Value) -> Value {
    json!({ "idempotency_key": key, "commands": commands })
}

macro_rules! route {
    ($method:expr, $path:expr, [$($need:expr),*], $body:expr) => {
        Route {
            method: $method,
            path: $path,
            needs: &[$($need),*],
            body: $body,
        }
    };
}

static ROUTES: &[Route] = &[
    route!(
        "GET",
        "/offices/{office_id}/billing-config",
        ["setup.office"],
        None
    ),
    route!(
        "PUT",
        "/offices/{office_id}/billing-config",
        ["setup.office"],
        Some(office_billing_config_body)
    ),
    route!(
        "POST",
        "/offices/{office_id}/closures",
        ["setup.catalog"],
        Some(close_office_day_body)
    ),
    route!(
        "GET",
        "/offices/{office_id}/closures/preview?on=2099-01-01",
        ["schedule.view"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/undo",
        ["schedule.book"],
        Some(undo_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/break-glass",
        ["breakglass.use"],
        Some(breakglass_body)
    ),
    route!(
        "POST",
        "/break-glass/{use_id}/review",
        ["breakglass.review"],
        Some(review_use_body)
    ),
    route!(
        "POST",
        "/break-glass/{use_id}/review/undo",
        ["breakglass.review"],
        Some(undo_review_body)
    ),
    route!(
        "POST",
        "/users/{user_id}/deactivate",
        ["users.manage"],
        Some(user_action_body)
    ),
    route!(
        "POST",
        "/users/{user_id}/undo-deactivation",
        ["users.manage"],
        Some(user_action_body)
    ),
    route!(
        "POST",
        "/users/{user_id}/reactivate",
        ["users.manage"],
        Some(user_action_body)
    ),
    route!(
        "POST",
        "/users/{user_id}/clear-second-factor",
        ["users.manage"],
        Some(user_action_body)
    ),
    route!(
        "POST",
        "/sessions/{session_id}/end",
        ["users.manage"],
        Some(session_action_body)
    ),
    route!(
        "POST",
        "/fee-schedules/{fee_schedule_id}/fees",
        ["setup.catalog"],
        Some(set_fee_body)
    ),
    route!("GET", "/patients/{patient_id}", ["patient.view"], None),
    route!(
        "POST",
        "/patients/{patient_id}/coverage",
        ["patient.edit"],
        Some(coverage_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/coverage-cards",
        ["patient.edit"],
        Some(scan_card_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/coverage-cards/files",
        ["patient.edit"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/coverage/{coverage_id}/cards/{document_id}",
        ["patient.view"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/coverage-order-suggestion?insurance_plan_id=01JD00000000000000000099ZZ&subscriber_person_id=01JD00000000000000000099ZZ&subscriber_relationship=child&effective_from=2026-01-01",
        ["patient.view"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/coverage/{coverage_id}/verifications",
        ["patient.edit"],
        Some(verification_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/coverages/{coverage_id}/accumulator-corrections",
        ["patient.edit"],
        Some(accumulator_correction_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/details",
        ["patient.edit"],
        Some(details_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/provider-of-record",
        ["patient.edit"],
        Some(provider_of_record_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/treatment-follow-up-owner",
        ["patient.edit"],
        Some(follow_up_owner_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/recall-plan",
        ["patient.edit"],
        Some(recall_plan_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/outreach-stop",
        ["patient.edit", "schedule.view"],
        Some(outreach_stop_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/communication-preference",
        ["patient.edit"],
        Some(communication_preference_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/marketing-consent",
        ["patient.edit"],
        Some(marketing_consent_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/marketing-messages",
        ["patient.edit"],
        Some(marketing_message_body)
    ),
    route!(
        "GET",
        "/appointments/{appointment_id}/reminder-target",
        ["schedule.view"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/recall-contacts",
        ["patient.edit", "schedule.view"],
        Some(recall_contact_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/referral",
        ["patient.edit"],
        Some(referral_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/incoming-referrals",
        ["patient.view"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/incoming-referrals",
        ["patient.edit"],
        Some(incoming_referral_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/incoming-referrals/{incoming_referral_id}/consult-report",
        ["note.write"],
        Some(consult_report_body)
    ),
    route!("GET", "/charts/{chart_id}/referrals", ["chart.view"], None),
    route!(
        "POST",
        "/charts/{chart_id}/referrals",
        ["plan.write"],
        Some(outgoing_referral_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/referrals/{referral_id}/status",
        ["chart.record"],
        Some(referral_status_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/referrals/{referral_id}/report",
        ["chart.record"],
        Some(specialist_report_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/predeterminations",
        ["patient.edit"],
        Some(predetermination_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/predetermination-requests",
        ["patient.edit"],
        Some(predetermination_request_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/registration",
        ["patient.view"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/record-bundle",
        ["security.audit_view", "patient.view", "claim.view"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/forms",
        ["patient.view"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/forms",
        ["patient.edit"],
        Some(file_signed_form_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/forms/hipaa-refusal",
        ["patient.edit"],
        Some(hipaa_refusal_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/forms/files",
        ["patient.edit"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/forms/{form_signature_id}/file",
        ["patient.view"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/ledger",
        ["money.view_ledger"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/family-statement",
        ["money.view_ledger"],
        None
    ),
    route!(
        "GET",
        "/patients/{patient_id}/membership",
        ["money.view_ledger", "patient.view"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/memberships",
        ["money.charge", "patient.view"],
        Some(enrol_membership_body)
    ),
    route!("GET", "/patients/{patient_id}/claims", ["claim.view"], None),
    route!(
        "GET",
        "/patients/{patient_id}/claims/attachable-documents",
        ["claim.prepare"],
        None
    ),
    route!(
        "POST",
        "/patients/{patient_id}/claims",
        ["claim.prepare"],
        Some(create_claim_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/attachments",
        ["claim.prepare"],
        Some(attach_claim_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/submit",
        ["claim.prepare"],
        Some(claim_action_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/reject",
        ["claim.prepare"],
        Some(reject_claim_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/deny",
        ["claim.adjudicate"],
        Some(deny_claim_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/eob",
        ["claim.adjudicate", "claim.post_payment"],
        Some(eob_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/recoupments",
        ["claim.post_payment"],
        Some(recoupment_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/unpost-payment",
        ["claim.post_payment"],
        Some(unpost_payment_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/close",
        ["claim.adjudicate"],
        Some(claim_action_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/discard",
        ["claim.prepare"],
        Some(claim_action_body)
    ),
    route!(
        "POST",
        "/claims/{claim_id}/replace",
        ["claim.prepare"],
        Some(claim_action_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/charges",
        ["money.charge"],
        Some(charges_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/receipts",
        ["money.receive"],
        Some(receipt_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/payment-plans",
        ["money.receive"],
        Some(payment_plan_body)
    ),
    route!(
        "POST",
        "/payment-plans/{plan_id}/end",
        ["money.receive"],
        Some(end_payment_plan_body)
    ),
    route!(
        "POST",
        "/patients/{patient_id}/credit/apply",
        ["money.receive"],
        Some(apply_credit_body)
    ),
    route!(
        "POST",
        "/allocations/{allocation_id}/unapply",
        ["money.receive"],
        Some(unapply_body)
    ),
    route!(
        "POST",
        "/receipts/{receipt_id}/refund",
        ["money.refund"],
        Some(refund_body)
    ),
    route!(
        "POST",
        "/journal-entries/{entry_id}/reverse",
        ["money.reverse_any"],
        Some(reverse_entry_body)
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/reschedule",
        ["schedule.book"],
        Some(reschedule_body)
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/rebook",
        ["schedule.book"],
        Some(rebook_body)
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/shift",
        ["schedule.book"],
        Some(shift_body)
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/events/{event_id}/reliability-excuse",
        ["schedule.book"],
        Some(reliability_excuse_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/reliability",
        ["schedule.view"],
        None
    ),
    route!(
        "GET",
        "/appointments/{appointment_id}/good-faith-estimate",
        ["schedule.book", "patient.view"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/good-faith-estimate",
        ["schedule.book", "patient.view"],
        Some(give_good_faith_estimate_body)
    ),
    route!(
        "GET",
        "/appointments/{appointment_id}/move-check?starts_local=2026-11-12T09:00:00&minutes=30&operatory_id=01JD00000000000000000099ZZ&provider_id=01JD00000000000000000099ZZ",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/arrive",
        ["schedule.flow"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/seat",
        ["schedule.flow"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/check-out",
        ["schedule.flow"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/confirm",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/left-message",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/no-show",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/cancel",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/deposit",
        ["money.receive"],
        Some(collect_deposit_body)
    ),
    route!(
        "POST",
        "/appointments/{appointment_id}/deposit/apply",
        ["money.receive"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/waitlist/{waitlist_entry_id}/remove",
        ["schedule.book"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/waitlist/offers/{offer_id}/accept",
        ["schedule.book"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/waitlist/offers/{offer_id}/decline",
        ["schedule.book"],
        Some(waitlist_action_body)
    ),
    route!(
        "GET",
        "/online-booking/intake-requests/{request_id}/openings?from=2026-11-12&through=2026-11-13",
        ["schedule.book"],
        None
    ),
    route!(
        "POST",
        "/online-booking/intake-requests/{request_id}/accept",
        ["patient.edit", "schedule.book"],
        Some(accept_web_intake_body)
    ),
    route!(
        "POST",
        "/online-booking/intake-requests/{request_id}/decline",
        ["schedule.book"],
        Some(waitlist_action_body)
    ),
    route!(
        "GET",
        "/web-staging/submissions/{submission_id}",
        ["patient.view"],
        None
    ),
    route!(
        "POST",
        "/web-staging/submissions/{submission_id}/process",
        ["patient.edit"],
        Some(process_web_submission_body)
    ),
    route!(
        "POST",
        "/web-staging/submissions/{submission_id}/decline",
        ["patient.edit"],
        Some(decline_web_submission_body)
    ),
    route!(
        "GET",
        "/tasks/{task_id}",
        ["schedule.view", "patient.view"],
        None
    ),
    route!(
        "POST",
        "/tasks/{task_id}/assign",
        ["patient.edit"],
        Some(assign_task_body)
    ),
    route!(
        "POST",
        "/tasks/{task_id}/snooze",
        ["patient.edit"],
        Some(snooze_task_body)
    ),
    route!(
        "POST",
        "/tasks/{task_id}/reopen",
        ["patient.edit"],
        Some(reopen_task_body)
    ),
    route!(
        "POST",
        "/tasks/{task_id}/complete",
        ["patient.edit"],
        Some(complete_task_body)
    ),
    route!(
        "POST",
        "/tasks/{task_id}/cancel",
        ["patient.edit"],
        Some(cancel_task_body)
    ),
    route!(
        "GET",
        "/patients/{patient_id}/tasks",
        ["schedule.view", "patient.view"],
        None
    ),
    route!(
        "GET",
        "/worklists/saved/{worklist_id}/run",
        ["schedule.view"],
        None
    ),
    route!(
        "PUT",
        "/worklists/saved/{worklist_id}",
        ["schedule.view"],
        Some(update_saved_worklist_body)
    ),
    route!(
        "POST",
        "/worklists/saved/{worklist_id}/retire",
        ["schedule.view"],
        Some(retire_saved_worklist_body)
    ),
    route!(
        "POST",
        "/late-cancel-fees/{fee_id}/waive",
        ["money.close_period"],
        Some(waive_fee_body)
    ),
    route!(
        "POST",
        "/lab-cases/{lab_case_id}/try-in",
        ["schedule.book"],
        Some(lab_case_try_in_body)
    ),
    route!(
        "POST",
        "/lab-cases/{lab_case_id}/patient-contacts",
        ["patient.edit", "schedule.view"],
        Some(lab_case_contact_body)
    ),
    route!("GET", "/charts/{chart_id}/state", ["chart.view"], None),
    route!("GET", "/charts/{chart_id}/header", ["chart.view"], None),
    route!("GET", "/charts/{chart_id}/summary", ["chart.view"], None),
    route!("GET", "/charts/{chart_id}/estimate", ["chart.view"], None),
    route!("GET", "/charts/{chart_id}/history", ["chart.view"], None),
    route!(
        "GET",
        "/charts/{chart_id}/prescriptions",
        ["chart.view"],
        None
    ),
    route!(
        "POST",
        "/charts/{chart_id}/prescriptions",
        ["note.sign", "chart.record"],
        Some(write_prescription_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/prescriptions/check",
        ["chart.view"],
        Some(check_prescription_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/prescriptions/{prescription_id}/annotations",
        ["chart.record"],
        Some(annotate_prescription_body)
    ),
    route!("GET", "/charts/{chart_id}/notes", ["note.view"], None),
    route!(
        "GET",
        "/charts/{chart_id}/plan-version",
        ["chart.view"],
        None
    ),
    route!("GET", "/charts/{chart_id}/perio", ["chart.view"], None),
    route!(
        "GET",
        "/charts/{chart_id}/perio/exams?on=2026-11-11",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/perio/staging-evidence",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/perio/exams/{exam_id}",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/perio/exams/{exam_id}/comparison",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/perio/exams/{exam_id}/export",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/perio/exams/{exam_id}/versions",
        ["chart.view"],
        None
    ),
    route!(
        "POST",
        "/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions",
        ["plan.write", "chart.view"],
        Some(srp_decision_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/perio/surface-recession",
        ["chart.record", "chart.view"],
        Some(surface_recession_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/perio/print",
        ["chart.view"],
        None
    ),
    route!("GET", "/charts/{chart_id}/entries", ["chart.view"], None),
    route!(
        "GET",
        "/charts/{chart_id}/today-visit",
        ["schedule.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/procedure-codes",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/planned-items",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/bookable-plan-items?office_id=01JD0000000000000000000003",
        ["schedule.book"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/booking-history?office_id=01JD0000000000000000000003",
        ["schedule.book"],
        None
    ),
    route!("GET", "/charts/{chart_id}/stops", ["chart.view"], None),
    route!(
        "POST",
        "/charts/{chart_id}/commands#set_show_primary_teeth",
        ["chart.record"],
        Some(show_primary_teeth_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#no_known_allergies",
        ["chart.record"],
        Some(no_known_allergies_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#review_history",
        ["chart.record"],
        Some(review_history_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#acknowledge_history",
        ["chart.record"],
        Some(acknowledge_history_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#record_history",
        ["chart.record"],
        Some(record_history_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#premed_taken",
        ["chart.record"],
        Some(premed_taken_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#add_note_revision",
        ["note.write"],
        Some(first_note_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#register_document",
        ["chart.record"],
        Some(register_document_body)
    ),
    route!("GET", "/charts/{chart_id}/documents", ["chart.view"], None),
    route!(
        "GET",
        "/charts/{chart_id}/documents/files",
        ["chart.view"],
        None
    ),
    route!(
        "GET",
        "/charts/{chart_id}/documents/{document_id}/file",
        ["chart.view"],
        None
    ),
    route!("GET", "/documents/{document_id}/file", ["chart.view"], None),
    route!(
        "POST",
        "/api-clients/{api_client_id}/revoke",
        ["security.admin"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/integrations/{integration_id}/rerun",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/integrations/{integration_id}/pause",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/integrations/{integration_id}/resume",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "GET",
        "/workflows/rules/{rule_id}/versions",
        ["setup.office"],
        None
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/versions",
        ["setup.office"],
        Some(workflow_version_body)
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/submit",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/activate",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/pause",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/resume",
        ["setup.office"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/workflows/rules/{rule_id}/rollback",
        ["setup.office"],
        Some(workflow_rollback_body)
    ),
    route!("GET", "/workflows/runs/{run_id}", ["setup.office"], None),
    route!(
        "POST",
        "/workflows/approvals/{approval_id}/resolve",
        ["setup.office"],
        Some(workflow_approval_body)
    ),
    route!(
        "POST",
        "/workflows/alerts/{alert_id}/acknowledge",
        ["patient.view"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/workflows/alerts/{alert_id}/dismiss",
        ["patient.view"],
        Some(waitlist_action_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#plan_items",
        ["plan.write"],
        Some(plan_items_body)
    ),
    route!(
        "POST",
        "/charts/{chart_id}/commands#set_plan_phase_target",
        ["plan.write"],
        Some(set_plan_phase_target_body)
    ),
];

fn route_key(method: &str, path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    format!("{method} {path}")
}

fn request_path(template: &str) -> &str {
    template.split('#').next().unwrap_or(template)
}

const ROUTER_CALLS: [&str; 6] = [
    "route",
    "fallback",
    "with_state",
    "nest",
    "fallback_service",
    "join",
];
const PARSER_HINT: &str = "extend router_id_routes in existence_leaks.rs to read this form";

fn is_identifier_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn skip_balanced(text: &str) -> Result<&str, String> {
    let mut depth = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(&text[index + 1..]);
                }
            }
            _ => {}
        }
    }
    Err(format!(
        "unbalanced parentheses in the router; {PARSER_HINT}"
    ))
}

fn router_methods(path: &str, handlers: &str) -> Result<Vec<String>, String> {
    let mut rest = handlers
        .trim_start()
        .strip_prefix(',')
        .ok_or_else(|| format!("{path}: no handler chain; {PARSER_HINT}"))?
        .trim_start();
    let mut methods = Vec::new();
    loop {
        let name: String = rest
            .chars()
            .take_while(|c| is_identifier_character(*c))
            .collect();
        if !HTTP_METHODS.contains(&name.as_str()) || !rest[name.len()..].starts_with('(') {
            return Err(format!(
                "{path}: handler chain has {:?} where get, post, put, delete or patch was expected; {PARSER_HINT}",
                rest.chars().take(40).collect::<String>()
            ));
        }
        methods.push(name.to_uppercase());
        rest = skip_balanced(&rest[name.len()..])?.trim_start();
        match rest.strip_prefix('.') {
            Some(next) => rest = next.trim_start(),
            None => break,
        }
    }
    if !rest.trim_start_matches([',', ' ', '\n']).starts_with(')') {
        return Err(format!(
            "{path}: unexpected text after the handler chain: {:?}; {PARSER_HINT}",
            rest.chars().take(40).collect::<String>()
        ));
    }
    Ok(methods)
}

fn called_methods(body: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (index, _) in body.match_indices('.') {
        let name: String = body[index + 1..]
            .chars()
            .take_while(|c| is_identifier_character(*c))
            .collect();
        if !name.is_empty() && body[index + 1 + name.len()..].starts_with('(') {
            names.insert(name);
        }
    }
    names
}

fn router_id_routes() -> Result<BTreeSet<String>, String> {
    let router_body = super::router_source::composed_router();
    let unknown: Vec<String> = called_methods(&router_body)
        .into_iter()
        .filter(|name| {
            !ROUTER_CALLS.contains(&name.as_str()) && !HTTP_METHODS.contains(&name.as_str())
        })
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "the router calls {unknown:?}, which the parser does not allow; {PARSER_HINT}"
        ));
    }
    if router_body.matches(".nest(").count() != router_body.matches(".nest(\"/api\", api)").count()
    {
        return Err(format!(
            "the router nests something other than \"/api\"; {PARSER_HINT}"
        ));
    }
    if router_body.matches(".fallback(api_not_found)").count() != 1 {
        return Err(format!(
            "the router must have exactly one .fallback(api_not_found); {PARSER_HINT}"
        ));
    }
    let routing = router_body
        .split(".fallback(api_not_found)")
        .next()
        .ok_or("the router has no fallback")?;
    let after_fallback = &router_body[routing.len()..];
    if after_fallback.contains(".route(") {
        return Err(format!(
            "the router adds a .route( after .fallback(; {PARSER_HINT}"
        ));
    }
    let mut routes = BTreeSet::new();
    for chunk in routing.split(".route(").skip(1) {
        let chunk = chunk.trim_start();
        let path = chunk
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .ok_or_else(|| {
                format!(
                    "a .route( whose path is not a string literal: {}; {PARSER_HINT}",
                    chunk.lines().next().unwrap_or_default()
                )
            })?;
        let handlers = &chunk[path.len() + 2..];
        let methods = router_methods(path, handlers)?;
        if path.contains('{') {
            for method in methods {
                routes.insert(format!("{method} {path}"));
            }
        }
    }
    Ok(routes)
}

fn names_a_task(reason: &str) -> bool {
    reason
        .split("PK-")
        .skip(1)
        .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn table_id_routes() -> BTreeSet<String> {
    let covered = ROUTES
        .iter()
        .map(|route| route_key(route.method, route.path));
    let exempt = EXEMPTIONS
        .iter()
        .map(|exemption| route_key(exemption.method, exemption.path));
    covered.chain(exempt).collect()
}

#[test]
fn every_route_taking_an_id_is_covered_or_exempt_with_a_reason() {
    let router = router_id_routes().unwrap_or_else(|failure| panic!("{failure}"));
    let table = table_id_routes();
    let unlisted: Vec<_> = router.difference(&table).collect();
    let stale: Vec<_> = table.difference(&router).collect();
    assert!(
        unlisted.is_empty(),
        "routes missing from ROUTES or EXEMPTIONS in existence_leaks.rs: {unlisted:?}"
    );
    assert!(
        stale.is_empty(),
        "ROUTES or EXEMPTIONS name routes the router does not have: {stale:?}"
    );
    let reasonless: Vec<_> = EXEMPTIONS
        .iter()
        .filter(|exemption| !names_a_task(exemption.reason))
        .map(|exemption| route_key(exemption.method, exemption.path))
        .collect();
    assert!(
        reasonless.is_empty(),
        "exemptions whose reason does not name a PK-<n> task: {reasonless:?}"
    );
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

struct World {
    app: Router,
    store: Store,
}

fn request(method: &str, path: &str, cookie: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

impl World {
    async fn new() -> World {
        let store = startup::every_day_demo_store().unwrap();
        let app = router(AppState::new(store.clone(), Mode::Demo), None);
        World { app, store }
    }

    async fn send(&self, request: Request<Body>) -> (Reply, Option<String>) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
            value
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_string()
        });
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (Reply { status, body }, cookie)
    }

    async fn sign_in(&self, user_id: &str) -> String {
        let request = request(
            Method::POST.as_str(),
            "/api/session",
            None,
            Some(json!({ "user_id": user_id })),
        );
        let (reply, cookie) = self.send(request).await;
        assert_eq!(reply.status, StatusCode::OK);
        cookie.unwrap()
    }

    async fn create_user(&self, number: u64, permissions: Vec<&'static str>) -> String {
        let user_id = format!("01JD{number:022}");
        let id = user_id.clone();
        self.store
            .call(move |db| {
                let conn = db.conn();
                conn.execute("INSERT INTO user (id, name) VALUES (?1, 'Fixture')", [&id])
                    .unwrap();
                conn.execute("INSERT INTO role (id, name) VALUES (?1, 'Fixture')", [&id])
                    .unwrap();
                conn.execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?1, ?1, '2000-01-01')",
                    [&id],
                )
                .unwrap();
                for permission in permissions {
                    conn.execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [&id, permission],
                    )
                    .unwrap();
                }
            })
            .await
            .unwrap();
        user_id
    }

    async fn first_id(&self, sql: &'static str) -> String {
        self.store
            .call(move |db| db.conn().query_row(sql, [], |row| row.get(0)).unwrap())
            .await
            .unwrap()
    }

    async fn filed_document(&self) -> String {
        self.store
            .call(|db| {
                let id = "01JD0000000000000000000F01";
                db.conn()
                    .execute(
                        "INSERT INTO document (id, chart_id, relative_path, checksum, kind, \
                                               media_type, status, teeth, last_event_id) \
                         SELECT ?1, chart_id, chart_id || '/leak-check.png', \
                                '0000000000000000000000000000000000000000000000000000000000000000', \
                                'scan', 'image/png', 'registered', '[]', id \
                         FROM chart_event LIMIT 1",
                        [id],
                    )
                    .unwrap();
                id.to_string()
            })
            .await
            .unwrap()
    }

    async fn filed_form_signature(&self) -> String {
        let patient_id = self
            .first_id("SELECT id FROM patient ORDER BY id LIMIT 1")
            .await;
        self.store
            .call(move |db| {
                let doc_id = "01JD000000000000000FORMDOC";
                let sig_id = "01JD000000000000000FORMSIG";
                let chart_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO document (id, chart_id, relative_path, checksum, kind, \
                                               media_type, status, teeth, last_event_id) \
                         SELECT ?1, ?2, ?2 || '/leak-form.pdf', \
                                '0000000000000000000000000000000000000000000000000000000000000000', \
                                'form', 'application/pdf', 'registered', '[]', id \
                         FROM chart_event LIMIT 1",
                        [doc_id, chart_id.as_str()],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO form_signature (id, position, patient_id, form_type, status, \
                                                     document_id, signer_name, signed_on, filed_at, \
                                                     filed_by, filed_from, command_id) \
                         SELECT ?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM form_signature), \
                                ?2, 'hipaa_acknowledgment', 'on_file', ?3, 'Leak Signer', \
                                '2026-11-24', '2026-11-24T12:00:00.000Z', ?4, '127.0.0.1', id \
                         FROM command LIMIT 1",
                        [sig_id, patient_id.as_str(), doc_id, prakari::demo::DEMO_USER_ID],
                    )
                    .unwrap();
                sig_id.to_string()
            })
            .await
            .unwrap()
    }

    async fn opened_use(&self) -> String {
        let opener = self
            .create_user(BREAKGLASS_OPENER, vec!["breakglass.use"])
            .await;
        let patient_id = self
            .first_id("SELECT id FROM patient ORDER BY id LIMIT 1")
            .await;
        self.store
            .call(move |db| {
                prakari::breakglass::open_breakglass(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &opener,
                        idempotency_key: "leak-check-use",
                        request_hash: "leak-check-use",
                    },
                    &prakari::breakglass::NewBreakglassUse {
                        patient_id: &patient_id,
                        reason_code: "patient_on_phone",
                        note: "patient called about tomorrow",
                    },
                )
                .unwrap()
            })
            .await
            .unwrap()
    }

    async fn opened_session(&self) -> String {
        self.store
            .call(|db| {
                prakari::sessions::open_session(
                    db,
                    &prakari::sessions::NewSession {
                        user_id: prakari::demo::DEMO_USER_ID,
                        address: "127.0.0.1",
                        device: "Chrome",
                        outside_office: false,
                        second_factor: false,
                    },
                )
                .unwrap()
            })
            .await
            .unwrap()
    }

    async fn existing_ids(&self) -> Values {
        let mut ids = Values::new();
        ids.insert("use_id".to_string(), self.opened_use().await);
        ids.insert("session_id".to_string(), self.opened_session().await);
        ids.insert(
            "user_id".to_string(),
            prakari::demo::DEMO_USER_ID.to_string(),
        );
        ids.insert(
            "office_id".to_string(),
            self.first_id("SELECT id FROM office ORDER BY id LIMIT 1")
                .await,
        );
        ids.insert(
            "fee_schedule_id".to_string(),
            self.first_id("SELECT id FROM fee_schedule ORDER BY id LIMIT 1")
                .await,
        );
        ids.insert(
            "patient_id".to_string(),
            self.first_id("SELECT id FROM patient ORDER BY id LIMIT 1")
                .await,
        );
        ids.insert(
            "coverage_id".to_string(),
            self.first_id("SELECT id FROM coverage ORDER BY id LIMIT 1")
                .await,
        );
        ids.insert(
            "chart_id".to_string(),
            self.first_id("SELECT chart_id FROM perio_exam LIMIT 1")
                .await,
        );
        ids.insert(
            "exam_id".to_string(),
            self.first_id("SELECT id FROM perio_exam LIMIT 1").await,
        );
        ids.insert(
            "claim_id".to_string(),
            self.first_id("SELECT id FROM claim LIMIT 1").await,
        );
        ids.insert(
            "appointment_id".to_string(),
            self.first_id("SELECT id FROM appointment LIMIT 1").await,
        );
        ids.insert(
            "event_id".to_string(),
            self.first_id("SELECT id FROM appointment_event LIMIT 1")
                .await,
        );
        ids.insert(
            "lab_case_id".to_string(),
            self.first_id("SELECT id FROM lab_case LIMIT 1").await,
        );
        ids.insert(
            "allocation_id".to_string(),
            self.first_id("SELECT id FROM allocation LIMIT 1").await,
        );
        ids.insert(
            "entry_id".to_string(),
            self.first_id("SELECT id FROM journal_entry ORDER BY id LIMIT 1")
                .await,
        );
        ids.insert("document_id".to_string(), self.filed_document().await);
        ids.insert(
            "form_signature_id".to_string(),
            self.filed_form_signature().await,
        );
        ids.insert(
            "receipt_id".to_string(),
            self.first_id("SELECT id FROM receipt LIMIT 1").await,
        );
        ids.insert(
            "prescription_id".to_string(),
            self.first_id("SELECT id FROM prescription LIMIT 1").await,
        );
        ids.insert("plan_id".to_string(), self.open_payment_plan().await);
        ids.insert(
            "referral_id".to_string(),
            self.created_outgoing_referral().await,
        );
        ids.insert(
            "incoming_referral_id".to_string(),
            self.created_incoming_referral().await,
        );
        let (waitlist_entry_id, offer_id, fee_id) = self.seed_waitlist_and_fee().await;
        ids.insert("waitlist_entry_id".to_string(), waitlist_entry_id);
        ids.insert("offer_id".to_string(), offer_id);
        ids.insert("fee_id".to_string(), fee_id);
        let request_id = self.seed_web_intake_request().await;
        ids.insert("request_id".to_string(), request_id);
        let submission_id = self.seed_web_submission().await;
        ids.insert("submission_id".to_string(), submission_id);
        let task_id = self
            .seed_staff_task(&ids["office_id"], &ids["patient_id"])
            .await;
        ids.insert("task_id".to_string(), task_id);
        let worklist_id = self.seed_saved_worklist().await;
        ids.insert("worklist_id".to_string(), worklist_id);
        ids.insert("api_client_id".to_string(), self.created_api_client().await);
        ids.insert(
            "integration_id".to_string(),
            self.first_id("SELECT id FROM integration ORDER BY id LIMIT 1")
                .await,
        );
        let (rule_id, run_id, approval_id, alert_id) = self
            .seed_workflow_entities(&ids["office_id"], &ids["patient_id"])
            .await;
        ids.insert("rule_id".to_string(), rule_id);
        ids.insert("run_id".to_string(), run_id);
        ids.insert("approval_id".to_string(), approval_id);
        ids.insert("alert_id".to_string(), alert_id);
        ids
    }

    async fn seed_saved_worklist(&self) -> String {
        let creator = self
            .create_user(7_999_991, vec!["schedule.view", "patient.view"])
            .await;
        self.store
            .call(move |db| {
                prakari::saved_worklists::create_saved_worklist(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "existence-leak-saved-worklist",
                        request_hash: "existence-leak-saved-worklist",
                    },
                    &prakari::saved_worklists::NewSavedWorklist {
                        name: "Leak Check Worklist",
                        source_report: "unconfirmed",
                        filters: &prakari::saved_worklists::SavedWorklistFilters::default(),
                        columns: &[],
                        sort_column: None,
                        sort_dir: prakari::saved_worklists::SortDir::Asc,
                        shared: true,
                    },
                )
                .unwrap()
                .id
            })
            .await
            .unwrap()
    }

    async fn seed_workflow_entities(
        &self,
        office_id: &str,
        patient_id: &str,
    ) -> (String, String, String, String) {
        let office_id = office_id.to_string();
        let patient_id = patient_id.to_string();
        self.store
            .call(move |db| {
                let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
                let spec = prakari::workflows::criteria::RuleSpec {
                    trigger: prakari::workflows::criteria::TriggerSpec::DomainEvent {
                        event_types: vec!["task.created".to_string()],
                    },
                    criteria: prakari::workflows::criteria::CriteriaNode::All { all: vec![] },
                    actions: vec![prakari::workflows::criteria::ActionSpec::InAppAlert {
                        severity: prakari::workflows::criteria::AlertSeverity::Fyi,
                        title: "Leak Alert".to_string(),
                        body: "Seeded alert".to_string(),
                        delay_minutes: None,
                    }],
                };
                let rule = prakari::workflows::create_workflow_rule_draft(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &owner,
                        idempotency_key: "el-seed-wf-rule",
                        request_hash: "el-seed-wf-rule",
                    },
                    &prakari::workflows::NewWorkflowRuleDraft {
                        slug: "el-seed-wf-rule",
                        name: "Leak Seed Rule",
                        description: None,
                        office_id: Some(&office_id),
                        debounce_seconds: 0,
                        max_recursion_depth: 3,
                        spec: &spec,
                    },
                )
                .unwrap();
                let ver_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM workflow_rule_version WHERE rule_id = ?1 LIMIT 1",
                        [&rule.id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let run_id = "01ELWFRUN00000000000000001".to_string();
                let step_id = "01ELWFSTEP0000000000000001".to_string();
                let approval_id = "01ELWFAPPR0000000000000001".to_string();
                let alert_id = "01ELWFALRT0000000000000001".to_string();
                db.conn()
                    .execute(
                        "INSERT INTO workflow_run \
                         (id, rule_id, rule_version_id, office_id, patient_id, dedupe_key, recursion_depth, status, trace_json, started_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, 'el-dedupe', 0, 'awaiting_approval', '{}', '2026-12-01T00:00:00.000Z')",
                        [&run_id, &rule.id, &ver_id, &office_id, &patient_id],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO workflow_step \
                         (id, run_id, step_index, action_kind, status, attempts, max_attempts, input_json, output_json, idempotency_key, updated_at) \
                         VALUES (?1, ?2, 0, 'propose_record_write', 'completed', 1, 3, '{}', '{}', 'el-step-key', '2026-12-01T00:00:00.000Z')",
                        [&step_id, &run_id],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO workflow_approval \
                         (id, run_id, step_id, rule_id, office_id, patient_id, proposed_action, proposed_payload_json, summary, status, requested_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'note', '{}', 'Seed approval', 'pending', '2026-12-01T00:00:00.000Z')",
                        [&approval_id, &run_id, &step_id, &rule.id, &office_id, &patient_id],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO workflow_in_app_alert \
                         (id, rule_id, run_id, office_id, patient_id, severity, title, body, status, created_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, 'fyi', 'Seed alert', 'Seed body', 'active', '2026-12-01T00:00:00.000Z')",
                        [&alert_id, &rule.id, &run_id, &office_id, &patient_id],
                    )
                    .unwrap();
                (rule.id, run_id, approval_id, alert_id)
            })
            .await
            .unwrap()
    }

    async fn seed_staff_task(&self, office_id: &str, patient_id: &str) -> String {
        let creator = self
            .create_user(7_999_992, vec!["patient.edit", "patient.view"])
            .await;
        let office_id = office_id.to_string();
        let patient_id = patient_id.to_string();
        self.store
            .call(move |db| {
                prakari::tasks::create_staff_task(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "existence-leak-staff-task",
                        request_hash: "existence-leak-staff-task",
                    },
                    &prakari::tasks::NewStaffTask {
                        office_id: &office_id,
                        patient_id: Some(&patient_id),
                        entity_kind: prakari::tasks::TaskEntityKind::Patient,
                        entity_id: Some(&patient_id),
                        title: "Existence leak task",
                        notes: None,
                        priority: prakari::tasks::TaskPriority::Important,
                        assigned_user_id: Some(&creator),
                        assigned_role_id: None,
                        due_on: None,
                    },
                )
                .map(|detail| detail.task.id)
            })
            .await
            .unwrap()
            .unwrap()
    }

    async fn created_api_client(&self) -> String {
        let creator = self.create_user(7_999_993, vec!["security.admin"]).await;
        self.store
            .call(move |db| {
                prakari::api_clients::create_api_client(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "existence-leak-api-client",
                        request_hash: "existence-leak-api-client",
                    },
                    &prakari::api_clients::NewApiClient {
                        name: "Existence Leak Client",
                        scopes: &["report.production"],
                        office_id: None,
                        acting_user_id: None,
                        rate_limit_per_minute: Some(60),
                        sandbox: true,
                    },
                )
                .unwrap()
                .id
            })
            .await
            .unwrap()
    }

    async fn created_outgoing_referral(&self) -> String {
        let creator = self.create_user(7_999_997, vec!["plan.write"]).await;
        let chart_id = self
            .first_id("SELECT id FROM chart WHERE role = 'office' ORDER BY id LIMIT 1")
            .await;
        self.store
            .call(move |db| {
                let recipient_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM referral_provider WHERE direction IN ('outgoing', 'both') LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let dentist_id: String = db
                    .conn()
                    .query_row("SELECT id FROM provider LIMIT 1", [], |row| row.get(0))
                    .unwrap();
                let request = prakari::commands::CommandRequest {
                    user_id: &creator,
                    idempotency_key: "existence-leak-outgoing-referral",
                    request_hash: "existence-leak-outgoing-referral",
                };
                prakari::referrals::create_outgoing_referral(
                    db,
                    &request,
                    &prakari::referrals::NewOutgoingReferral {
                        chart_id: &chart_id,
                        recipient_provider_id: &recipient_id,
                        referring_provider_id: &dentist_id,
                        plan_item_id: None,
                        tooth: Some("19"),
                        reason: "Endodontic evaluation",
                        urgency: prakari::referrals::ReferralUrgency::Routine,
                        sent_on: None,
                        document_ids: &[],
                        note_id: None,
                        coverage_id: None,
                        attach_active_coverage: false,
                    },
                )
                .unwrap()
            })
            .await
            .unwrap()
    }

    async fn created_incoming_referral(&self) -> String {
        let creator = self.create_user(7_999_996, vec!["patient.edit"]).await;
        let patient_id = self
            .first_id("SELECT id FROM patient ORDER BY id LIMIT 1")
            .await;
        self.store
            .call(move |db| {
                let provider_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM referral_provider WHERE direction IN ('incoming', 'both') LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let request = prakari::commands::CommandRequest {
                    user_id: &creator,
                    idempotency_key: "existence-leak-incoming-referral",
                    request_hash: "existence-leak-incoming-referral",
                };
                prakari::referrals::record_incoming_referral(
                    db,
                    &request,
                    &prakari::referrals::NewIncomingReferral {
                        patient_id: &patient_id,
                        referring_provider_id: &provider_id,
                        reason: "Implant consultation".into(),
                        received_on: None,
                    },
                )
                .unwrap()
                .id
            })
            .await
            .unwrap()
    }

    async fn seed_waitlist_and_fee(&self) -> (String, String, String) {
        let creator = self
            .create_user(
                WAITLIST_CREATOR,
                vec!["schedule.book", "setup.catalog", "schedule.view"],
            )
            .await;
        self.store
            .call(move |db| {
                let office_id: String = db
                    .conn()
                    .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                let patients: Vec<String> = db
                    .conn()
                    .prepare("SELECT id FROM patient ORDER BY id LIMIT 2")
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                let (first_patient, second_patient) = (&patients[0], &patients[1]);
                let entry_id = prakari::waitlist_policy::add_waitlist_entry(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "leak-wl-entry",
                        request_hash: "leak-wl-entry",
                    },
                    &prakari::waitlist_policy::NewWaitlistEntry {
                        office_id: &office_id,
                        patient_id: second_patient,
                        provider_id: None,
                        appointment_type_id: None,
                        needed_minutes: 30,
                        priority: prakari::waitlist_policy::WaitlistPriority::Normal,
                        notes: None,
                    },
                )
                .unwrap();
                let appt_id: String = db
                    .conn()
                    .query_row(
                        "SELECT appointment.id FROM appointment \
                         JOIN chart ON chart.id = appointment.chart_id \
                         WHERE chart.patient_id = ?1 ORDER BY appointment.id LIMIT 1",
                        [first_patient],
                        |row| row.get(0),
                    )
                    .unwrap();
                let offer_id = "01JD000000000000000000WLO1".to_string();
                let fee_id = "01JD000000000000000000LCF1".to_string();
                let command_id: String = db
                    .conn()
                    .query_row("SELECT id FROM command ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                let journal_entry_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM journal_entry ORDER BY id LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO waitlist_offer \
                         (id, waitlist_entry_id, source_appointment_id, office_id, \
                          starts_local, ends_local, offer_order, status, offered_at, command_id) \
                         VALUES (?1, ?2, ?3, ?4, '2027-01-05T10:00:00', '2027-01-05T11:00:00', \
                                 1, 'offered', '2026-11-03T12:00:00.000Z', ?5)",
                        [&offer_id, &entry_id, &appt_id, &office_id, &command_id],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO late_cancel_fee \
                         (id, appointment_id, patient_id, office_id, journal_entry_id, \
                          amount_cents, code, note, command_id) \
                         VALUES (?1, ?2, ?3, ?4, ?5, 7500, 'D9986', 'Late cancel', ?6)",
                        [
                            &fee_id,
                            &appt_id,
                            first_patient,
                            &office_id,
                            &journal_entry_id,
                            &command_id,
                        ],
                    )
                    .unwrap();
                (entry_id, offer_id, fee_id)
            })
            .await
            .unwrap()
    }

    async fn seed_web_intake_request(&self) -> String {
        let creator = self.create_user(7_999_994, vec!["schedule.book"]).await;
        self.store
            .call(move |db| {
                let office_id: String = db
                    .conn()
                    .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                let type_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM appointment_type WHERE is_hidden = 0 ORDER BY id LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let created = prakari::online_intake::submit_web_intake_request(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "leak-web-intake-req",
                        request_hash: "leak-web-intake-req",
                    },
                    &prakari::online_intake::WebIntakeSubmission {
                        office_id: &office_id,
                        first_name: "Leak",
                        last_name: "Check",
                        birth_date: chrono::NaiveDate::from_ymd_opt(1990, 5, 10).unwrap(),
                        mobile_phone: None,
                        email: None,
                        chief_concern: None,
                        requested_appointment_type_id: &type_id,
                        requested_provider_id: None,
                        requested_starts_local: None,
                        insurance_plan_id: None,
                        member_id: None,
                        group_number: None,
                        card_front_base64: None,
                        card_back_base64: None,
                        pre_arrival_forms_completed: false,
                    },
                )
                .unwrap();
                created.id
            })
            .await
            .unwrap()
    }

    async fn seed_web_submission(&self) -> String {
        self.store
            .call(|db| {
                let office_id: String = db
                    .conn()
                    .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                prakari::web_staging::stage_web_submission(
                    db,
                    &prakari::web_staging::NewWebSubmission {
                        office_id: &office_id,
                        source: "website",
                        external_id: "leak-check-sub-1",
                        kind: prakari::web_staging::WebSubmissionKind::IntakeForm,
                        raw_json: r#"{"first_name":"Leak","last_name":"Probe"}"#,
                    },
                )
                .unwrap()
                .id
            })
            .await
            .unwrap()
    }

    async fn open_payment_plan(&self) -> String {
        let creator = self.create_user(PLAN_CREATOR, vec!["money.receive"]).await;
        let patient_id = self
            .first_id("SELECT id FROM patient ORDER BY id LIMIT 1")
            .await;
        self.store
            .call(move |db| {
                let office_id: String = db
                    .conn()
                    .query_row(
                        "SELECT home_office_id FROM patient WHERE id = ?1",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let today = prakari::local_time::local_today(db, &office_id).unwrap();
                prakari::payment_plans::set_up_payment_plan(
                    db,
                    &prakari::commands::CommandRequest {
                        user_id: &creator,
                        idempotency_key: "leak-check-plan",
                        request_hash: "leak-check-plan",
                    },
                    &prakari::payment_plans::NewPaymentPlan {
                        patient_id: &patient_id,
                        total_cents: 580_000,
                        down_cents: 100_000,
                        monthly_cents: 20_000,
                        monthly_count: 24,
                        first_monthly_on: today,
                    },
                )
                .unwrap()
            })
            .await
            .unwrap()
    }

    async fn row_counts(&self) -> BTreeMap<String, i64> {
        self.store
            .call(|db| {
                let conn = db.conn();
                let tables: Vec<String> = conn
                    .prepare(
                        "SELECT name FROM sqlite_master \
                         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                    )
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                tables
                    .into_iter()
                    .map(|table| {
                        let count = conn
                            .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                                row.get(0)
                            })
                            .unwrap();
                        (table, count)
                    })
                    .collect()
            })
            .await
            .unwrap()
    }

    async fn last_audit_row(&self) -> (String, Option<String>, String) {
        self.store
            .call(|db| {
                db.conn()
                    .query_row(
                        "SELECT action, permission, outcome FROM audit_event \
                         ORDER BY position DESC LIMIT 1",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }
}

type Values = BTreeMap<String, String>;

fn path_slots(template: &str) -> Vec<String> {
    request_path(template)
        .split('{')
        .skip(1)
        .filter_map(|rest| rest.split('}').next())
        .map(str::to_string)
        .collect()
}

fn full_path(template: &str, values: &Values) -> String {
    let mut path = request_path(template).to_string();
    for (slot, value) in values {
        path = path.replace(&format!("{{{slot}}}"), value);
    }
    format!("/api{path}")
}

fn permission_sets(needs: &'static [&'static str]) -> Vec<(Vec<&'static str>, Vec<&'static str>)> {
    let mut sets: Vec<_> = needs
        .iter()
        .map(|missing| {
            (
                vec![*missing],
                needs
                    .iter()
                    .copied()
                    .filter(|need| need != missing)
                    .collect(),
            )
        })
        .collect();
    sets.push((needs.to_vec(), Vec::new()));
    sets
}

struct Denial {
    body: Vec<u8>,
    audit: (String, Option<String>, String),
}

struct Case {
    world: World,
    route: &'static Route,
    label: String,
    existing: Values,
    attempts: u64,
}

impl Case {
    async fn new(route: &'static Route) -> Case {
        let world = World::new().await;
        let existing = world.existing_ids().await;
        let route_label = route_key(route.method, route.path);
        let label = match route.path.split_once('#') {
            Some((_, command)) => format!("{route_label} [{command}]"),
            None => route_label,
        };
        Case {
            world,
            route,
            label,
            existing,
            attempts: 0,
        }
    }

    async fn attempt(&mut self, cookie: &str, slot: &str, id: &str) -> Reply {
        self.attempts += 1;
        let mut values = self.existing.clone();
        values.insert(slot.to_string(), id.to_string());
        let key = format!("attempt-{}", self.attempts);
        let body = self.route.body.map(|body| body(&key));
        let path = full_path(self.route.path, &values);
        self.world
            .send(request(self.route.method, &path, Some(cookie), body))
            .await
            .0
    }

    async fn denial(&mut self, cookie: &str, slot: &str, id: &str) -> Result<Denial, String> {
        let before = self.world.row_counts().await;
        let reply = self.attempt(cookie, slot, id).await;
        let after = self.world.row_counts().await;
        if reply.status != StatusCode::FORBIDDEN {
            return Err(format!("{slot}={id} answered {}", reply.status));
        }
        let changed: Vec<String> = after
            .iter()
            .filter(|(table, count)| before.get(*table) != Some(count))
            .map(|(table, count)| format!("{table} {} -> {count}", before[table]))
            .collect();
        let expected = vec![format!(
            "{AUDIT_TABLE} {} -> {}",
            before[AUDIT_TABLE],
            before[AUDIT_TABLE] + 1
        )];
        if changed != expected {
            return Err(format!(
                "{slot}={id} wrote {changed:?}, expected only {expected:?}"
            ));
        }
        let audit = self.world.last_audit_row().await;
        if audit.2 != "denied" {
            return Err(format!(
                "{slot}={id} wrote an audit row with outcome {}",
                audit.2
            ));
        }
        Ok(Denial {
            body: reply.body,
            audit,
        })
    }

    async fn check_slot(
        &mut self,
        cookie: &str,
        missing: &[&str],
        slot: &str,
        failures: &mut Vec<String>,
    ) {
        let ids = [
            self.existing[slot].clone(),
            MISSING.to_string(),
            MALFORMED.to_string(),
        ];
        let mut denials = Vec::new();
        for id in &ids {
            match self.denial(cookie, slot, id).await {
                Ok(denial) => denials.push(denial),
                Err(failure) => {
                    failures.push(format!("{} without {missing:?}: {failure}", self.label))
                }
            }
        }
        let Some(first) = denials.first() else {
            return;
        };
        for denial in &denials {
            if denial.body != first.body {
                failures.push(format!(
                    "{} without {missing:?}: bodies differ across {slot} values: {:?} vs {:?}",
                    self.label,
                    String::from_utf8_lossy(&first.body),
                    String::from_utf8_lossy(&denial.body)
                ));
            }
            if denial.audit != first.audit {
                failures.push(format!(
                    "{} without {missing:?}: denied rows differ across {slot} values: {:?} vs {:?}",
                    self.label, first.audit, denial.audit
                ));
            }
            let named = denial.audit.1.as_deref().unwrap_or_default();
            let names_a_missing_permission = missing.contains(&named)
                || IMPLIED_PERMISSIONS
                    .iter()
                    .any(|(weaker, stronger)| *weaker == named && missing.contains(stronger));
            if !names_a_missing_permission {
                failures.push(format!(
                    "{} without {missing:?}: the denied row names {named:?}",
                    self.label
                ));
            }
        }
    }

    async fn run(&mut self, failures: &mut Vec<String>) {
        let mut next_user = FIRST_FIXTURE_USER;
        let holder = self
            .world
            .create_user(next_user, self.route.needs.to_vec())
            .await;
        let holder_cookie = self.world.sign_in(&holder).await;
        let slots = path_slots(self.route.path);
        let existing_id = self.existing[&slots[0]].clone();
        let sanity = self.attempt(&holder_cookie, &slots[0], &existing_id).await;
        if sanity.status == StatusCode::FORBIDDEN || sanity.status == StatusCode::UNAUTHORIZED {
            failures.push(format!(
                "{}: a caller holding {:?} got {}, so the table under-declares what the route needs",
                self.label, self.route.needs, sanity.status
            ));
        }
        let mut callers = Vec::new();
        for (missing, held) in permission_sets(self.route.needs) {
            next_user += 1;
            let user = self.world.create_user(next_user, held).await;
            callers.push((missing, self.world.sign_in(&user).await));
        }
        for (missing, cookie) in &callers {
            for slot in &slots {
                self.check_slot(cookie, missing, slot, failures).await;
            }
        }
    }
}

#[tokio::test]
async fn every_route_taking_an_id_gives_the_same_403_and_one_denied_row_for_existing_unknown_and_malformed_ids()
 {
    let mut failures = Vec::new();
    for route in ROUTES {
        Case::new(route).await.run(&mut failures).await;
    }
    assert!(
        failures.is_empty(),
        "{OFFICE_SCOPING_BELONGS_TO_PK_350}\n{}",
        failures.join("\n")
    );
}

#[tokio::test]
async fn appointment_undo_without_permissions_denies_real_unknown_and_malformed_events_identically()
{
    let world = World::new().await;
    let appointment_id = world
        .first_id("SELECT appointment_id FROM appointment_event WHERE type = 'arrived' LIMIT 1")
        .await;
    let named = appointment_id.clone();
    let event_id: String = world.store.call(move |db| {
        db.conn().query_row(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 ORDER BY position DESC LIMIT 1",
            [named],
            |row| row.get(0),
        ).unwrap()
    }).await.unwrap();
    let user = world.create_user(FIRST_FIXTURE_USER, Vec::new()).await;
    let cookie = world.sign_in(&user).await;
    let mut first_body = None;
    for event in [event_id.as_str(), MISSING, MALFORMED] {
        let before = world.row_counts().await;
        let (reply, _) = world
            .send(request(
                "POST",
                &format!("/api/appointments/{appointment_id}/undo"),
                Some(&cookie),
                Some(json!({ "event_id": event })),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.body).unwrap(),
            json!({ "error": "forbidden" })
        );
        if let Some(body) = &first_body {
            assert_eq!(&reply.body, body);
        } else {
            first_body = Some(reply.body);
        }
        assert_eq!(
            world.last_audit_row().await,
            (
                "undo_appointment_event".to_string(),
                Some("schedule.book".to_string()),
                "denied".to_string(),
            )
        );
        let mut expected = before;
        *expected.get_mut(AUDIT_TABLE).unwrap() += 1;
        assert_eq!(world.row_counts().await, expected);
    }
}

#[tokio::test]
async fn either_schedule_permission_reaches_undo_refusals_and_unknown_ids_are_not_found() {
    let world = World::new().await;
    let appointment_id = world
        .first_id("SELECT appointment_id FROM appointment_event WHERE type = 'arrived' LIMIT 1")
        .await;
    let event_id = world
        .first_id("SELECT id FROM appointment_event WHERE type = 'arrived' LIMIT 1")
        .await;
    for (number, permission) in [
        (FIRST_FIXTURE_USER, "schedule.book"),
        (FIRST_FIXTURE_USER + 1, "schedule.flow"),
    ] {
        let user = world.create_user(number, vec![permission]).await;
        let cookie = world.sign_in(&user).await;
        for (appointment, event, status, error) in [
            (
                appointment_id.as_str(),
                event_id.as_str(),
                StatusCode::CONFLICT,
                "undo_by_another_user",
            ),
            (
                appointment_id.as_str(),
                MISSING,
                StatusCode::NOT_FOUND,
                "not_found",
            ),
            (
                appointment_id.as_str(),
                MALFORMED,
                StatusCode::NOT_FOUND,
                "not_found",
            ),
            (
                MISSING,
                event_id.as_str(),
                StatusCode::NOT_FOUND,
                "not_found",
            ),
            (
                MALFORMED,
                event_id.as_str(),
                StatusCode::NOT_FOUND,
                "not_found",
            ),
        ] {
            let (reply, _) = world
                .send(request(
                    "POST",
                    &format!("/api/appointments/{appointment}/undo"),
                    Some(&cookie),
                    Some(json!({ "event_id": event })),
                ))
                .await;
            assert_eq!(reply.status, status, "{permission}: {appointment}/{event}");
            assert_eq!(
                serde_json::from_slice::<Value>(&reply.body).unwrap()["error"],
                error
            );
        }
    }
    for (appointment, event) in [
        (appointment_id.as_str(), event_id.as_str()),
        (MISSING, MISSING),
        (MALFORMED, MALFORMED),
    ] {
        let before = world.row_counts().await;
        let (reply, _) = world
            .send(request(
                "POST",
                &format!("/api/appointments/{appointment}/undo"),
                None,
                Some(json!({ "event_id": event })),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.body).unwrap(),
            json!({ "error": "unauthenticated" })
        );
        assert_eq!(world.row_counts().await, before);
    }
}

const SEEDER_PERMISSIONS: [&str; 6] = [
    "chart.view",
    "chart.record",
    "chart.correct_own",
    "note.write",
    "note.sign",
    "plan.write",
];

struct ChartIdCommand {
    command: &'static str,
    needs: &'static str,
    target: &'static str,
    body: fn(&str) -> Value,
}

fn undo_command(id: &str) -> Value {
    json!({ "command": "undo", "undone_command_id": id, "reason": "entered by mistake" })
}

fn enter_in_error_command(id: &str) -> Value {
    json!({ "command": "enter_in_error", "stream": { "procedure": id }, "reason": "wrong tooth" })
}

fn revise_procedure_command(id: &str) -> Value {
    json!({
        "command": "revise_procedure",
        "procedure_id": id,
        "code": "T0002",
        "target": {
            "numbering_system": "universal",
            "tooth": "8",
            "surfaces": null,
            "region_kind": null,
            "region": null,
        },
        "reason": "wrong tooth",
    })
}

fn add_perio_readings_command(id: &str) -> Value {
    json!({
        "command": "add_perio_readings",
        "exam_id": id,
        "entries": [{ "teeth": { "first": 12, "last": 12 }, "sites": ["L"], "depth_mm": 3, "bleeding": null }],
    })
}

fn revise_perio_exam_command(id: &str) -> Value {
    json!({
        "command": "revise_perio_exam",
        "exam_id": id,
        "entries": [{ "teeth": { "first": 12, "last": 12 }, "sites": ["L"], "depth_mm": 5, "bleeding": null }],
        "reason": "probe slipped",
    })
}

fn stage_perio_exam_command(id: &str) -> Value {
    json!({ "command": "stage_perio_exam", "exam_id": id, "stage": 3, "grade": "B" })
}

fn finish_perio_exam_command(id: &str) -> Value {
    json!({ "command": "finish_perio_exam", "exam_id": id, "acknowledge_incomplete": true })
}

fn record_bone_loss_command(id: &str) -> Value {
    json!({ "command": "record_bone_loss", "exam_id": id, "bone_loss_pct": 30 })
}

fn revise_missing_reason_command(id: &str) -> Value {
    json!({
        "command": "revise_missing_reason",
        "finding_id": id,
        "missing_reason": "periodontal",
        "reason": "chart review",
    })
}

fn revise_extraction_cause_command(id: &str) -> Value {
    json!({
        "command": "revise_missing_reason",
        "procedure_id": id,
        "missing_reason": "periodontal",
        "reason": "operative note",
    })
}

fn revise_history_command(id: &str) -> Value {
    json!({
        "command": "revise_history",
        "kind": "problem",
        "id": id,
        "name": "asthma, controlled",
        "detail": null,
        "reason": "clarified",
    })
}

fn history_entered_in_error_command(id: &str) -> Value {
    json!({ "command": "history_entered_in_error", "kind": "problem", "id": id, "reason": "wrong patient" })
}

fn history_inactivated_command(id: &str) -> Value {
    json!({ "command": "history_inactivated", "kind": "problem", "id": id, "reason": "resolved" })
}

fn undo_show_primary_teeth_command(id: &str) -> Value {
    json!({ "command": "undo_show_primary_teeth", "undone_command_id": id })
}

fn send_lab_case_command(id: &str) -> Value {
    json!({
        "command": "send_lab_case",
        "plan_item_ids": [id],
        "lab_id": "lab",
        "provider_id": "provider",
        "material": "Zirconia",
        "impression_on": "2026-11-10",
        "impression_method": "impression",
        "due_on": "2099-12-31",
    })
}

fn advance_lab_case_command(id: &str) -> Value {
    json!({ "command": "advance_lab_case", "lab_case_id": id, "stage": "shipped" })
}

fn receive_lab_case_command(id: &str) -> Value {
    json!({ "command": "receive_lab_case", "lab_case_id": id })
}

fn record_lab_invoice_command(id: &str) -> Value {
    json!({
        "command": "record_lab_invoice",
        "lab_case_id": id,
        "amount_cents": 78000,
        "invoice_number": "DA-5531",
    })
}

fn link_lab_case_visit_command(id: &str) -> Value {
    json!({
        "command": "link_lab_case_visit",
        "lab_case_id": id,
        "appointment_id": null,
    })
}

fn sign_note_command(id: &str) -> Value {
    json!({ "command": "sign_note", "note_id": id, "revision_hash": "0" })
}

fn add_note_revision_command(id: &str) -> Value {
    json!({ "command": "add_note_revision", "note_id": id, "body": "Revised text." })
}

fn accept_plan_item_command(id: &str) -> Value {
    json!({ "command": "accept_plan_item", "plan_item_id": id })
}

fn decline_plan_item_command(id: &str) -> Value {
    json!({ "command": "decline_plan_item", "plan_item_id": id, "reason": "finances" })
}

fn set_plan_item_referred_command(id: &str) -> Value {
    json!({ "command": "set_plan_item_referred", "plan_item_id": id, "referred": true })
}

fn link_plan_alternatives_command(id: &str) -> Value {
    json!({
        "command": "link_plan_alternatives",
        "item_ids": [id, id],
        "longevity_notes": [null, null],
    })
}

fn review_history_command(id: &str) -> Value {
    json!({
        "command": "review_history",
        "lists": ["allergy"],
        "appointment_id": id,
    })
}

fn acknowledge_history_command(id: &str) -> Value {
    json!({
        "command": "acknowledge_history",
        "signer_name": "Alex Rivera",
        "appointment_id": id,
    })
}

const CHART_ID_COMMANDS: [ChartIdCommand; 27] = [
    ChartIdCommand {
        command: "undo",
        needs: "chart.correct_own",
        target: "history_command",
        body: undo_command,
    },
    ChartIdCommand {
        command: "enter_in_error",
        needs: "chart.correct_own",
        target: "procedure",
        body: enter_in_error_command,
    },
    ChartIdCommand {
        command: "revise_procedure",
        needs: "chart.correct_own",
        target: "procedure",
        body: revise_procedure_command,
    },
    ChartIdCommand {
        command: "add_perio_readings",
        needs: "chart.record",
        target: "perio_exam",
        body: add_perio_readings_command,
    },
    ChartIdCommand {
        command: "revise_perio_exam",
        needs: "chart.correct_own",
        target: "perio_exam",
        body: revise_perio_exam_command,
    },
    ChartIdCommand {
        command: "stage_perio_exam",
        needs: "chart.record",
        target: "perio_exam",
        body: stage_perio_exam_command,
    },
    ChartIdCommand {
        command: "finish_perio_exam",
        needs: "chart.record",
        target: "perio_exam",
        body: finish_perio_exam_command,
    },
    ChartIdCommand {
        command: "record_bone_loss",
        needs: "chart.record",
        target: "perio_exam",
        body: record_bone_loss_command,
    },
    ChartIdCommand {
        command: "revise_missing_reason",
        needs: "chart.correct_own",
        target: "finding",
        body: revise_missing_reason_command,
    },
    ChartIdCommand {
        command: "revise_missing_reason",
        needs: "chart.correct_own",
        target: "procedure",
        body: revise_extraction_cause_command,
    },
    ChartIdCommand {
        command: "revise_history",
        needs: "chart.record",
        target: "problem",
        body: revise_history_command,
    },
    ChartIdCommand {
        command: "history_entered_in_error",
        needs: "chart.record",
        target: "problem",
        body: history_entered_in_error_command,
    },
    ChartIdCommand {
        command: "history_inactivated",
        needs: "chart.record",
        target: "problem",
        body: history_inactivated_command,
    },
    ChartIdCommand {
        command: "undo_show_primary_teeth",
        needs: "chart.record",
        target: "show_primary_command",
        body: undo_show_primary_teeth_command,
    },
    ChartIdCommand {
        command: "send_lab_case",
        needs: "chart.record",
        target: "plan_item",
        body: send_lab_case_command,
    },
    ChartIdCommand {
        command: "advance_lab_case",
        needs: "chart.record",
        target: "lab_case",
        body: advance_lab_case_command,
    },
    ChartIdCommand {
        command: "receive_lab_case",
        needs: "chart.record",
        target: "lab_case",
        body: receive_lab_case_command,
    },
    ChartIdCommand {
        command: "record_lab_invoice",
        needs: "chart.record",
        target: "lab_case",
        body: record_lab_invoice_command,
    },
    ChartIdCommand {
        command: "link_lab_case_visit",
        needs: "chart.record",
        target: "lab_case",
        body: link_lab_case_visit_command,
    },
    ChartIdCommand {
        command: "sign_note",
        needs: "note.sign",
        target: "note",
        body: sign_note_command,
    },
    ChartIdCommand {
        command: "add_note_revision",
        needs: "note.write",
        target: "note",
        body: add_note_revision_command,
    },
    ChartIdCommand {
        command: "accept_plan_item",
        needs: "plan.write",
        target: "plan_item",
        body: accept_plan_item_command,
    },
    ChartIdCommand {
        command: "decline_plan_item",
        needs: "plan.write",
        target: "plan_item",
        body: decline_plan_item_command,
    },
    ChartIdCommand {
        command: "set_plan_item_referred",
        needs: "plan.write",
        target: "plan_item",
        body: set_plan_item_referred_command,
    },
    ChartIdCommand {
        command: "link_plan_alternatives",
        needs: "plan.write",
        target: "plan_item",
        body: link_plan_alternatives_command,
    },
    ChartIdCommand {
        command: "review_history",
        needs: "chart.record",
        target: "appointment",
        body: review_history_command,
    },
    ChartIdCommand {
        command: "acknowledge_history",
        needs: "chart.record",
        target: "appointment",
        body: acknowledge_history_command,
    },
];

struct ChartRows {
    chart_id: String,
    ids: BTreeMap<&'static str, String>,
}

struct SeededCharts {
    own: ChartRows,
    other: ChartRows,
}

impl World {
    async fn text(&self, sql: String) -> String {
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(&sql, [], |row| row.get(0))
                    .unwrap_or_else(|_| panic!("{sql}"))
            })
            .await
            .unwrap()
    }

    async fn seed_post(&self, cookie: &str, chart_id: &str, key: &str, command: Value) -> String {
        let body = chart_commands(key, json!([command]));
        let (reply, _) = self
            .send(request(
                "POST",
                &format!("/api/charts/{chart_id}/commands"),
                Some(cookie),
                Some(body),
            ))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
        serde_json::from_slice::<Value>(&reply.body).unwrap()["command_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn seed_chart(&self, cookie: &str, chart_id: &str) -> ChartRows {
        let mut ids = BTreeMap::new();
        let history_command = self
            .seed_post(
                cookie,
                chart_id,
                &format!("seed-history-{chart_id}"),
                json!({ "command": "record_history", "kind": "problem", "name": "asthma", "detail": null }),
            )
            .await;
        ids.insert("history_command", history_command);
        let show_command = self
            .seed_post(
                cookie,
                chart_id,
                &format!("seed-show-{chart_id}"),
                json!({ "command": "set_show_primary_teeth", "show": true }),
            )
            .await;
        ids.insert("show_primary_command", show_command);
        self.seed_post(
            cookie,
            chart_id,
            &format!("seed-note-{chart_id}"),
            json!({ "command": "add_note_revision", "body": "Seeded note." }),
        )
        .await;
        {
            self.seed_post(
                cookie,
                chart_id,
                &format!("seed-exam-{chart_id}"),
                json!({
                    "command": "record_perio_exam",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-11-11",
                        "entries": [{ "teeth": { "first": 12, "last": 12 }, "sites": ["B"], "depth_mm": 2, "bleeding": null }],
                    },
                }),
            )
            .await;
        }
        self.seed_post(
            cookie,
            chart_id,
            &format!("seed-finding-{chart_id}"),
            json!({
                "command": "record_finding",
                "input": {
                    "chart_id": chart_id,
                    "finding_type": "missing",
                    "observed_on": "2026-11-10",
                    "target": {
                        "numbering_system": "universal",
                        "tooth": "30",
                        "surfaces": null,
                        "region_kind": null,
                        "region": null,
                    },
                    "material": null,
                    "alloy": null,
                    "label": null,
                    "missing_reason": null,
                },
            }),
        )
        .await;
        let code_id = self
            .text("SELECT id FROM procedurecode ORDER BY id LIMIT 1".to_string())
            .await;
        self.seed_post(
            cookie,
            chart_id,
            &format!("seed-plan-{chart_id}"),
            json!({
                "command": "plan_items",
                "items": [{
                    "procedure_code_id": code_id,
                    "phase": 1,
                    "target": null,
                    "material": null,
                    "alloy": null,
                }],
            }),
        )
        .await;
        let plan_item = self
            .text(format!(
                "SELECT item.id FROM treatment_plan_item item \
                 JOIN treatment_plan_version version ON version.id = item.version_id \
                 JOIN treatment_plan plan ON plan.id = version.plan_id \
                 WHERE plan.chart_id = '{chart_id}' ORDER BY item.id LIMIT 1"
            ))
            .await;
        ids.insert("plan_item", plan_item.clone());
        let lab_id = self
            .text("SELECT id FROM lab WHERE name = 'Dental Arts'".to_string())
            .await;
        let mut send_lab_case = send_lab_case_command(&plan_item);
        send_lab_case["lab_id"] = json!(lab_id);
        send_lab_case["provider_id"] = json!("01JD0000000000000000000030");
        self.seed_post(
            cookie,
            chart_id,
            &format!("seed-lab-case-{chart_id}"),
            send_lab_case,
        )
        .await;
        self.store
            .call({
                let chart_id = chart_id.to_string();
                move |db| {
                    let visit_id = format!("leak-visit-{chart_id}");
                    db.conn()
                        .execute(
                            "INSERT INTO appointment \
                             (id, chart_id, office_id, starts_local, ends_local, tz_id, \
                              tzdata_version, start_utc_offset, end_utc_offset) \
                             SELECT ?1, ?2, office_id, '2099-01-01T09:00:00', '2099-01-01T10:00:00', \
                                    tz_id, tzdata_version, start_utc_offset, end_utc_offset \
                             FROM appointment LIMIT 1",
                            [visit_id.as_str(), chart_id.as_str()],
                        )
                        .unwrap();
                }
            })
            .await
            .unwrap();
        for (target, table) in [
            ("lab_case", "lab_case"),
            ("problem", "problem"),
            ("note", "note"),
            ("perio_exam", "perio_exam"),
            ("procedure", "procedure"),
            ("finding", "finding"),
            ("appointment", "appointment"),
        ] {
            let id = self
                .text(format!(
                    "SELECT id FROM {table} WHERE chart_id = '{chart_id}' ORDER BY id LIMIT 1"
                ))
                .await;
            ids.insert(target, id);
        }
        ChartRows {
            chart_id: chart_id.to_string(),
            ids,
        }
    }

    async fn seed_two_charts(&self) -> SeededCharts {
        let seeder = self
            .create_user(FIRST_FIXTURE_USER + 100, SEEDER_PERMISSIONS.to_vec())
            .await;
        let cookie = self.sign_in(&seeder).await;
        let own_chart = self
            .text(
                "SELECT chart.id FROM chart JOIN procedure ON procedure.chart_id = chart.id \
                 WHERE chart.role = 'office' AND chart.id NOT IN (SELECT chart_id FROM perio_exam) \
                 ORDER BY chart.id LIMIT 1"
                    .to_string(),
            )
            .await;
        let other_chart = self
            .text(format!(
                "SELECT chart.id FROM chart JOIN procedure ON procedure.chart_id = chart.id \
                 WHERE chart.role = 'office' AND chart.id <> '{own_chart}' \
                 AND chart.id NOT IN (SELECT chart_id FROM perio_exam) ORDER BY chart.id LIMIT 1"
            ))
            .await;
        let own = self.seed_chart(&cookie, &own_chart).await;
        let other = self.seed_chart(&cookie, &other_chart).await;
        SeededCharts { own, other }
    }
}

async fn chart_command_denial(
    world: &World,
    cookie: &str,
    chart_id: &str,
    commands: Vec<Value>,
    key: &str,
) -> Result<Denial, String> {
    let before = world.row_counts().await;
    let (reply, _) = world
        .send(request(
            "POST",
            &format!("/api/charts/{chart_id}/commands"),
            Some(cookie),
            Some(chart_commands(key, json!(commands))),
        ))
        .await;
    let after = world.row_counts().await;
    if reply.status != StatusCode::FORBIDDEN {
        return Err(format!(
            "answered {}: {}",
            reply.status,
            String::from_utf8_lossy(&reply.body)
        ));
    }
    let mut expected = before.clone();
    *expected.get_mut(AUDIT_TABLE).unwrap() += 1;
    if after != expected {
        let changed: Vec<_> = after
            .iter()
            .filter(|(table, count)| before.get(*table) != Some(count))
            .collect();
        return Err(format!("wrote {changed:?}, expected only one audit row"));
    }
    let audit = world.last_audit_row().await;
    if audit.2 != "denied" {
        return Err(format!("audit outcome {}", audit.2));
    }
    Ok(Denial {
        body: reply.body,
        audit,
    })
}

#[tokio::test]
async fn chart_commands_naming_a_row_deny_a_caller_without_the_permission_the_same_way_for_every_id()
 {
    let world = World::new().await;
    let charts = world.seed_two_charts().await;
    let others: Vec<&str> = SEEDER_PERMISSIONS.to_vec();
    let mut failures = Vec::new();
    let mut next_user = FIRST_FIXTURE_USER;
    for case in &CHART_ID_COMMANDS {
        let holding_the_rest: Vec<&'static str> = others
            .iter()
            .copied()
            .filter(|permission| {
                *permission != case.needs
                    && !(case.needs == "chart.correct_own" && *permission == "chart.correct_any")
            })
            .collect();
        for held in [Vec::new(), holding_the_rest] {
            next_user += 1;
            let user = world.create_user(next_user, held.clone()).await;
            let cookie = world.sign_in(&user).await;
            let ids = [
                charts.own.ids[case.target].clone(),
                charts.other.ids[case.target].clone(),
                MISSING.to_string(),
                MALFORMED.to_string(),
            ];
            let mut denials = Vec::new();
            for (attempt, id) in ids.iter().enumerate() {
                let key = format!("{}-{next_user}-{attempt}", case.command);
                match chart_command_denial(
                    &world,
                    &cookie,
                    &charts.own.chart_id,
                    vec![(case.body)(id)],
                    &key,
                )
                .await
                {
                    Ok(denial) => denials.push(denial),
                    Err(failure) => failures.push(format!(
                        "{} holding {held:?} with id {id}: {failure}",
                        case.command
                    )),
                }
            }
            let Some(first) = denials.first() else {
                continue;
            };
            let expected_action = match case.command {
                "revise_history" | "history_entered_in_error" | "history_inactivated" => {
                    "record_problem"
                }
                action => action,
            };
            let expected_audit = (
                expected_action.to_string(),
                Some(case.needs.to_string()),
                "denied".to_string(),
            );
            for denial in &denials {
                if denial.body != first.body {
                    failures.push(format!("{}: bodies differ across ids", case.command));
                }
                if denial.audit != expected_audit {
                    failures.push(format!(
                        "{} holding {held:?}: audit {:?}, expected {:?}",
                        case.command, denial.audit, expected_audit
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn a_chart_batch_with_one_unpermitted_command_is_denied_before_any_command_looks_up_its_id() {
    let world = World::new().await;
    let charts = world.seed_two_charts().await;
    let recorder = world
        .create_user(FIRST_FIXTURE_USER, vec!["chart.record"])
        .await;
    let cookie = world.sign_in(&recorder).await;
    for id in [
        charts.own.ids["procedure"].as_str(),
        charts.other.ids["procedure"].as_str(),
        MISSING,
        MALFORMED,
    ] {
        let denial = chart_command_denial(
            &world,
            &cookie,
            &charts.own.chart_id,
            vec![
                json!({ "command": "record_history", "kind": "problem", "name": "migraine", "detail": null }),
                enter_in_error_command(id),
            ],
            &format!("batch-{id}"),
        )
        .await
        .unwrap_or_else(|failure| panic!("{id}: {failure}"));
        assert_eq!(
            denial.audit,
            (
                "enter_in_error".to_string(),
                Some("chart.correct_own".to_string()),
                "denied".to_string()
            )
        );
    }
}

#[tokio::test]
async fn a_coverage_of_another_patient_and_a_missing_coverage_answer_unknown_coverage_identically()
{
    let world = World::new().await;
    let editor = world
        .create_user(FIRST_FIXTURE_USER, vec!["patient.edit"])
        .await;
    let cookie = world.sign_in(&editor).await;
    let pairs: Vec<(String, String)> = world
        .store
        .call(|db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT coverage.id, chart.patient_id FROM coverage \
                     JOIN chart ON chart.id = coverage.chart_id \
                     ORDER BY coverage.id",
                )
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    let (coverage_a, patient_a) = &pairs[0];
    let coverage_b = pairs
        .iter()
        .find(|(_, patient)| patient != patient_a)
        .map(|(coverage, _)| coverage.clone())
        .expect("the demo seeds coverage on more than one patient");
    assert_ne!(&coverage_b, coverage_a);
    let before: i64 = world
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM coverage_verification", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    let send = |coverage_id: &str, key: &str| {
        let path = format!("/api/patients/{patient_a}/coverage/{coverage_id}/verifications");
        world.send(request(
            Method::POST.as_str(),
            &path,
            Some(&cookie),
            Some(verification_body(key)),
        ))
    };
    let (foreign, _) = send(&coverage_b, "foreign").await;
    let (missing, _) = send(MISSING, "missing").await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(foreign.body, missing.body);
    assert_eq!(
        serde_json::from_slice::<Value>(&foreign.body).unwrap(),
        json!({ "error": "unknown_coverage" })
    );
    let after: i64 = world
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM coverage_verification", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(after, before);
}
