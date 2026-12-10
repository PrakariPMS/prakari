use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{FromRequestParts, MatchedPath, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use prakari::clinical::ClinicalError;
use prakari::commands::CommandError;
use prakari::local_time::ZoneError;
use prakari::second_factor::office_network::{self, Cidr};
use prakari::sha256::sha256_hex;
use prakari::users::SignInError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::services::{ServeDir, ServeFile};

use crate::hosted_replication::HostedReplicationMonitor;
use crate::payload::{
    self, ErrorPayload, ModePayload, ReplacementStillBookedPayload, ReservationConflictPayload,
    SlotConflictPayload, TlsStatusPayload,
};
use crate::payload::{
    AllergyAlertPayload, AllergyConflictPayload, BalanceBillingBlockedPayload, CloseBlockedPayload,
    CloseBlockerPayload, DuplicateCandidatePayload, DuplicatePatientPayload, EobDisplacesPayload,
    OfflineClockSkewExceededPayload, PerioSiteConflictPayload, PerioSitePayload,
    PredeterminationRequiredPayload, PregnancyRiskConflictPayload, PregnancyWarningPayload,
    ReliabilityRestrictedPayload,
};
use crate::session::{self, PendingChallenges, PendingEnrollments, SessionStatus, Sessions};
use crate::store::Store;
use crate::test_peer::PeerOverride;
use crate::tls::{self, TlsRuntime};
mod analytics;
mod booking;
mod breakglass;
mod chart_commands;
mod chart_reads;
mod chart_refusals;
mod claims;
mod closures;
mod coverage;
mod day_end;
mod documents;
mod exceptions;
mod fees;
mod flow;
mod forms;
mod good_faith;
mod hosted_replication;
mod hours;
mod integrations;
mod lab_cases;
mod labs;
mod ledger;
mod lists;
mod offline_clock;
mod online_intake;
mod people;
mod perio;
mod practice_export;
mod practice_preferences;
mod prescriptions;
mod record_bundle;
mod referrals;
mod reports;
mod sessions;
mod sign_in;
mod tasks;
mod users;
mod v1;
mod waitlist_policy;
mod web_staging;
mod workflows;
use self::analytics::{read_morning_huddle, read_practice_scorecard};
use self::booking::{
    list_appointment_types, post_appointment, post_rebook, post_reschedule, post_shift,
    read_booking_openings, read_booking_providers, read_day_book, read_gap_candidates,
    read_month_openings, read_move_check,
};
use self::breakglass::{
    post_breakglass, post_breakglass_review, post_breakglass_review_undo, read_breakglass_reviews,
};
use self::chart_commands::post_chart_command;
use self::chart_reads::{
    read_bookable_plan_items, read_booking_history, read_chart_entries, read_chart_estimate,
    read_chart_header, read_chart_notes, read_chart_planned_items, read_chart_procedure_codes,
    read_chart_state, read_chart_stops, read_chart_summary, read_medical_history,
    read_plan_version, read_staging_evidence,
};
use self::closures::{post_closure, read_closure_preview};
use self::coverage::{
    post_accumulator_correction, post_coverage, post_coverage_card, post_predetermination,
    post_predetermination_request, post_verification, read_coverage_card_file,
    read_coverage_order_suggestion, read_insurance_plans, read_unfiled_card_files,
};
use self::day_end::{post_close_period, post_deposit, post_reopen_period, read_day_sheet};
use self::documents::{
    document_refusal, read_chart_document_file, read_chart_documents, read_document_file,
    read_unregistered_files,
};
use self::exceptions::{
    put_exception_thresholds, read_daily_exceptions, read_exception_thresholds,
};
use self::fees::{
    post_dhmo_plan, post_fee, post_provider_plan_network, put_office_billing_config,
    put_plan_office_fee_schedule, read_fee_schedules, read_office_billing_config,
    read_plan_office_fee_schedules, read_procedure_codes, read_provider_plan_networks,
    read_report_procedure_codes,
};
use self::flow::{
    cancel_appointment, check_out, confirm_appointment, leave_message, mark_arrived, mark_no_show,
    post_reliability_excuse, read_patient_reliability, read_todays_visit, seat_patient,
    undo_appointment_event,
};
use self::forms::{
    post_hipaa_refusal, post_signed_form, read_patient_forms, read_signed_form_file,
    read_unfiled_form_files,
};
use self::good_faith::{post_good_faith_estimate, read_good_faith_estimate};
use self::hosted_replication::read_hosted_replication_status;
use self::hours::post_hours;
use self::integrations::{
    post_api_client, post_pause_integration, post_rerun_integration, post_resume_integration,
    post_revoke_api_client, put_outbound_messaging_pause, read_api_clients,
    read_diagnostics_snapshot, read_integrations, read_outbound_messaging_pause,
};
use self::lab_cases::{post_lab_case_patient_contact, post_lab_case_try_in};
use self::labs::{post_lab, read_labs};
use self::lists::{
    read_cancelled_visits, read_openings, read_recall_due, read_recall_unbooked, read_short_notice,
};
use self::offline_clock::{
    post_offline_heartbeat, read_offline_clock_status, read_offline_commands,
};
use self::online_intake::{
    post_accept_web_intake_request, post_decline_web_intake_request,
    post_online_booking_appointment, post_online_booking_rule, post_web_intake_request,
    read_online_booking_openings, read_online_booking_rules, read_web_intake_request_openings,
    read_web_intake_requests,
};
use self::people::{
    list_office_providers, post_communication_preference, post_marketing_consent,
    post_marketing_message, post_outreach_stop, post_patient, post_patient_merge,
    post_patient_merge_preview, post_patient_referral, post_person, post_person_details,
    post_provider_of_record, post_recall_contact, post_recall_plan, post_referral_source,
    post_treatment_follow_up_owner, read_campaign_recipients, read_patient, read_referral_sources,
    read_registration, read_reminder_target, read_staff, search_people, search_persons,
};
pub use self::perio::perio_exam_payload;
use self::perio::{
    export_perio_exam, post_perio_surface_recession, post_srp_decision, read_current_perio,
    read_past_perio_exam, read_perio_comparison, read_perio_exams, read_perio_versions,
    record_perio_print,
};
use self::practice_export::post_practice_export;
use self::practice_preferences::{
    post_analytics_goals, post_menu_overlay, post_perio_thresholds, post_reliability_policy,
    read_analytics_goals, read_menu_overlay, read_perio_thresholds, read_reliability_policy,
};
use self::prescriptions::{
    check_prescription_safety, post_prescription, post_prescription_annotation,
    read_chart_prescriptions,
};
use self::record_bundle::read_record_bundle;
use self::referrals::{
    post_consult_report, post_incoming_referral, post_outgoing_referral,
    post_outgoing_referral_status, post_referral_provider, post_specialist_report,
    read_incoming_referrals, read_outgoing_referrals, read_referral_providers,
};
use self::reports::{
    post_retire_saved_worklist, post_saved_worklist, post_worklist_batch_execute,
    post_worklist_batch_preview, put_saved_worklist, put_worklist_batch_policy, read_report,
    read_reports_index, read_saved_worklist_run, read_saved_worklists, read_worklist_batch_policy,
};
use self::sessions::{post_end_session, read_sessions};
use self::sign_in::{
    change_own_password, create_session, delete_session, list_offices, lock_session,
    post_enroll_second_factor, put_idle_lock, read_permissions, read_session, reset_password,
    start_second_factor, unlock_session, verify_session_second_factor,
};
use self::tasks::{
    post_assign_staff_task, post_cancel_staff_task, post_complete_staff_task,
    post_create_staff_task, post_reopen_staff_task, post_snooze_staff_task, read_patient_tasks,
    read_task, read_tasks,
};
use self::users::{
    post_clear_second_factor, post_deactivate_user, post_reactivate_user, post_undo_deactivation,
    read_users,
};
use self::v1::{
    post_v1_appointment, post_v1_imaging_ingest, post_v1_payment, read_openapi,
    read_v1_appointments, read_v1_integrations, read_v1_production, read_v1_sandbox_status,
};
use self::waitlist_policy::{
    post_accept_waitlist_offer, post_apply_deposit, post_collect_deposit,
    post_decline_waitlist_offer, post_practice_policies, post_remove_waitlist_entry,
    post_waitlist_entry, post_waive_late_cancel_fee, read_practice_policies, read_waitlist,
};
use self::web_staging::{
    post_decline_web_submission, post_process_web_submission, post_stage_web_submission,
    read_web_submission, read_web_submissions,
};
use self::workflows::{
    post_acknowledge_workflow_alert, post_activate_workflow_rule, post_create_workflow_rule,
    post_dismiss_workflow_alert, post_export_rule_pack, post_global_automation_pause,
    post_import_rule_pack, post_pause_workflow_rule, post_preview_rule_pack_import,
    post_preview_workflow_rule, post_resolve_workflow_approval, post_resume_workflow_rule,
    post_rollback_workflow_rule, post_save_workflow_rule_version, post_submit_workflow_rule,
    read_workflow_alerts, read_workflow_approvals, read_workflow_rule_versions,
    read_workflow_rules, read_workflow_run, read_workflow_runs,
};

const INDEX_FILE: &str = "index.html";
const ASSETS_DIR: &str = "assets";
const OPENAPI_PATH: &str = "/api/v1/openapi.json";
const API_DEFAULT_CACHE_CONTROL: &str = "private, no-store";
const OPENAPI_CACHE_CONTROL: &str = "public, max-age=3600";
const ASSET_IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const SPA_CACHE_CONTROL: &str = "no-cache";
const CLOSE_BLOCKED_MESSAGE: &str =
    "Items are still outstanding, so the books are not closed. Close anyway needs a reason.";
const DUPLICATE_PATIENT_MESSAGE: &str =
    "Someone with the same name and birth date, or the same mobile phone, is already on file.";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Demo,
    Database,
}

#[derive(Clone)]
pub struct AppState {
    pub(crate) store: Store,
    mode: Mode,
    sessions: Sessions,
    office_networks: Arc<Vec<Cidr>>,
    challenges: PendingChallenges,
    enrollments: PendingEnrollments,
    peer_override: Option<PeerOverride>,
    tls: Option<TlsRuntime>,
    hosted_replication: Option<HostedReplicationMonitor>,
    pub(crate) mcp_sessions: crate::mcp::session::McpSessionStore,
    started_at: std::time::Instant,
}

impl AppState {
    pub fn new(store: Store, mode: Mode) -> Self {
        Self::with_sessions(store, mode, Sessions::default())
    }

    pub fn with_sessions(store: Store, mode: Mode, sessions: Sessions) -> Self {
        let clock = sessions.clock();
        AppState {
            store,
            mode,
            sessions,
            office_networks: Arc::new(office_network::defaults()),
            challenges: PendingChallenges::with_clock(Arc::clone(&clock)),
            enrollments: PendingEnrollments::with_clock(clock),
            peer_override: None,
            tls: None,
            hosted_replication: None,
            mcp_sessions: crate::mcp::session::McpSessionStore::new(),
            started_at: std::time::Instant::now(),
        }
    }

    pub fn with_office_networks(mut self, networks: Vec<Cidr>) -> Self {
        self.office_networks = Arc::new(networks);
        self
    }

    pub fn with_peer_override(mut self, peer_override: PeerOverride) -> Self {
        self.peer_override = Some(peer_override);
        self
    }

    pub fn with_tls(mut self, tls: TlsRuntime) -> Self {
        self.tls = Some(tls);
        self
    }

    pub fn with_hosted_replication(mut self, monitor: HostedReplicationMonitor) -> Self {
        self.hosted_replication = Some(monitor);
        self
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn mcp_sessions(&self) -> &crate::mcp::session::McpSessionStore {
        &self.mcp_sessions
    }

    pub fn metrics_snapshot(&self) -> Vec<crate::metrics::RouteMetricsSnapshot> {
        self.store.metrics_snapshot()
    }

    pub fn reset_metrics(&self) {
        self.store.reset_metrics();
    }

    pub(crate) fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub(crate) fn hosted_replication_configured(&self) -> bool {
        self.hosted_replication.is_some()
    }
}

pub fn router(state: AppState, ui_directory: Option<PathBuf>) -> Router {
    let root = Router::new().route(
        "/mcp",
        post(crate::mcp::handle_mcp).delete(crate::mcp::handle_mcp_delete),
    );
    let api = Router::new()
        .route("/mode", get(read_mode))
        .route("/tls/status", get(read_tls_status))
        .route(
            "/hosted/replication-status",
            get(read_hosted_replication_status),
        )
        .route(
            "/session",
            get(read_session)
                .post(create_session)
                .delete(delete_session),
        )
        .route("/session/lock", post(lock_session))
        .route("/session/unlock", post(unlock_session))
        .route("/session/second-factor", post(verify_session_second_factor))
        .route("/me/second-factor/start", post(start_second_factor))
        .route("/me/second-factor", post(post_enroll_second_factor))
        .route("/sessions", get(read_sessions))
        .route("/sessions/{session_id}/end", post(post_end_session))
        .route("/practice/idle-lock", put(put_idle_lock))
        .route(
            "/practice/policies",
            get(read_practice_policies).post(post_practice_policies),
        )
        .route(
            "/practice/menu-overlay",
            get(read_menu_overlay).post(post_menu_overlay),
        )
        .route(
            "/practice/perio-thresholds",
            get(read_perio_thresholds).post(post_perio_thresholds),
        )
        .route(
            "/practice/analytics-goals",
            get(read_analytics_goals).post(post_analytics_goals),
        )
        .route(
            "/practice/reliability-policy",
            get(read_reliability_policy).post(post_reliability_policy),
        )
        .route("/practice/export", post(post_practice_export))
        .route(
            "/online-booking/rules",
            get(read_online_booking_rules).post(post_online_booking_rule),
        )
        .route(
            "/online-booking/openings",
            get(read_online_booking_openings),
        )
        .route(
            "/online-booking/intake-requests",
            get(read_web_intake_requests).post(post_web_intake_request),
        )
        .route(
            "/online-booking/intake-requests/{request_id}/openings",
            get(read_web_intake_request_openings),
        )
        .route(
            "/online-booking/intake-requests/{request_id}/accept",
            post(post_accept_web_intake_request),
        )
        .route(
            "/online-booking/intake-requests/{request_id}/decline",
            post(post_decline_web_intake_request),
        )
        .route(
            "/online-booking/appointments",
            post(post_online_booking_appointment),
        )
        .route(
            "/web-staging/submissions",
            get(read_web_submissions).post(post_stage_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}",
            get(read_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}/process",
            post(post_process_web_submission),
        )
        .route(
            "/web-staging/submissions/{submission_id}/decline",
            post(post_decline_web_submission),
        )
        .route("/password", post(change_own_password))
        .route("/users/password", post(reset_password))
        .route("/users", get(read_users))
        .route("/users/{user_id}/deactivate", post(post_deactivate_user))
        .route(
            "/users/{user_id}/undo-deactivation",
            post(post_undo_deactivation),
        )
        .route("/users/{user_id}/reactivate", post(post_reactivate_user))
        .route(
            "/users/{user_id}/clear-second-factor",
            post(post_clear_second_factor),
        )
        .route("/offices", get(list_offices))
        .route(
            "/offices/{office_id}/billing-config",
            get(read_office_billing_config).put(put_office_billing_config),
        )
        .route(
            "/plan-office-fee-schedules",
            get(read_plan_office_fee_schedules).put(put_plan_office_fee_schedule),
        )
        .route("/permissions", get(read_permissions))
        .route("/patients/{patient_id}/break-glass", post(post_breakglass))
        .route("/break-glass/reviews", get(read_breakglass_reviews))
        .route("/break-glass/{use_id}/review", post(post_breakglass_review))
        .route(
            "/break-glass/{use_id}/review/undo",
            post(post_breakglass_review_undo),
        )
        .route("/people", get(search_people).post(post_person))
        .route("/persons", get(search_persons))
        .route("/insurance-plans", get(read_insurance_plans))
        .route("/dhmo-plans", post(post_dhmo_plan))
        .route("/fee-schedules", get(read_fee_schedules))
        .route("/fee-schedules/{fee_schedule_id}/fees", post(post_fee))
        .route(
            "/provider-plan-networks",
            get(read_provider_plan_networks).post(post_provider_plan_network),
        )
        .route("/procedure-codes", get(read_procedure_codes))
        .route("/report-procedure-codes", get(read_report_procedure_codes))
        .route("/staff", get(read_staff))
        .route("/labs", get(read_labs).post(post_lab))
        .route(
            "/referral-sources",
            get(read_referral_sources).post(post_referral_source),
        )
        .route(
            "/referral-providers",
            get(read_referral_providers).post(post_referral_provider),
        )
        .route("/patients", post(post_patient))
        .route("/patients/merge/preview", post(post_patient_merge_preview))
        .route("/patients/merge", post(post_patient_merge))
        .route("/patients/{patient_id}", get(read_patient))
        .route("/patients/{patient_id}/coverage", post(post_coverage))
        .route(
            "/patients/{patient_id}/coverage-cards",
            post(post_coverage_card),
        )
        .route(
            "/patients/{patient_id}/coverage-cards/files",
            get(read_unfiled_card_files),
        )
        .route(
            "/patients/{patient_id}/coverage/{coverage_id}/cards/{document_id}",
            get(read_coverage_card_file),
        )
        .route(
            "/patients/{patient_id}/coverage-order-suggestion",
            get(read_coverage_order_suggestion),
        )
        .route(
            "/patients/{patient_id}/coverage/{coverage_id}/verifications",
            post(post_verification),
        )
        .route(
            "/patients/{patient_id}/coverages/{coverage_id}/accumulator-corrections",
            post(post_accumulator_correction),
        )
        .route("/patients/{patient_id}/details", post(post_person_details))
        .route(
            "/patients/{patient_id}/provider-of-record",
            post(post_provider_of_record),
        )
        .route(
            "/patients/{patient_id}/treatment-follow-up-owner",
            post(post_treatment_follow_up_owner),
        )
        .route("/patients/{patient_id}/recall-plan", post(post_recall_plan))
        .route(
            "/patients/{patient_id}/outreach-stop",
            post(post_outreach_stop),
        )
        .route(
            "/patients/{patient_id}/communication-preference",
            post(post_communication_preference),
        )
        .route(
            "/patients/{patient_id}/marketing-consent",
            post(post_marketing_consent),
        )
        .route(
            "/patients/{patient_id}/marketing-messages",
            post(post_marketing_message),
        )
        .route(
            "/outreach/campaign-recipients",
            get(read_campaign_recipients),
        )
        .route(
            "/appointments/{appointment_id}/reminder-target",
            get(read_reminder_target),
        )
        .route(
            "/patients/{patient_id}/recall-contacts",
            post(post_recall_contact),
        )
        .route(
            "/patients/{patient_id}/referral",
            post(post_patient_referral),
        )
        .route(
            "/patients/{patient_id}/incoming-referrals",
            get(read_incoming_referrals).post(post_incoming_referral),
        )
        .route(
            "/patients/{patient_id}/incoming-referrals/{incoming_referral_id}/consult-report",
            post(post_consult_report),
        )
        .route("/providers", get(list_office_providers))
        .route(
            "/patients/{patient_id}/predeterminations",
            post(post_predetermination),
        )
        .route(
            "/patients/{patient_id}/predetermination-requests",
            post(post_predetermination_request),
        )
        .route(
            "/patients/{patient_id}/registration",
            get(read_registration),
        )
        .route(
            "/patients/{patient_id}/record-bundle",
            get(read_record_bundle),
        )
        .route(
            "/patients/{patient_id}/forms",
            get(read_patient_forms).post(post_signed_form),
        )
        .route(
            "/patients/{patient_id}/forms/hipaa-refusal",
            post(post_hipaa_refusal),
        )
        .route(
            "/patients/{patient_id}/forms/files",
            get(read_unfiled_form_files),
        )
        .route(
            "/patients/{patient_id}/forms/{form_signature_id}/file",
            get(read_signed_form_file),
        )
        .merge(ledger::routes())
        .merge(claims::routes())
        .route("/day-sheet", get(read_day_sheet))
        .route("/reports", get(read_reports_index))
        .route("/reports/{name}", get(read_report))
        .route(
            "/worklists/saved",
            get(read_saved_worklists).post(post_saved_worklist),
        )
        .route("/worklists/saved/{worklist_id}", put(put_saved_worklist))
        .route(
            "/worklists/saved/{worklist_id}/retire",
            post(post_retire_saved_worklist),
        )
        .route(
            "/worklists/saved/{worklist_id}/run",
            get(read_saved_worklist_run),
        )
        .route(
            "/worklists/batch/preview",
            post(post_worklist_batch_preview),
        )
        .route(
            "/worklists/batch/execute",
            post(post_worklist_batch_execute),
        )
        .route(
            "/practice/worklist-batch-policy",
            get(read_worklist_batch_policy).put(put_worklist_batch_policy),
        )
        .route("/deposits", post(post_deposit))
        .route("/close-period", post(post_close_period))
        .route("/reopen-period", post(post_reopen_period))
        .route("/hours", post(post_hours))
        .route("/offices/{office_id}/closures", post(post_closure))
        .route(
            "/offices/{office_id}/closures/preview",
            get(read_closure_preview),
        )
        .route("/day-book", get(read_day_book))
        .route("/huddle", get(read_morning_huddle))
        .route("/scorecard", get(read_practice_scorecard))
        .route("/schedule/gap-candidates", get(read_gap_candidates))
        .route("/schedule/month-openings", get(read_month_openings))
        .route("/openings", get(read_openings))
        .route("/recall/due", get(read_recall_due))
        .route("/recall/unbooked", get(read_recall_unbooked))
        .route("/short-notice", get(read_short_notice))
        .route("/cancelled-visits", get(read_cancelled_visits))
        .route("/appointment-types", get(list_appointment_types))
        .route("/booking-providers", get(read_booking_providers))
        .route("/booking-openings", get(read_booking_openings))
        .route("/appointments", post(post_appointment))
        .route(
            "/appointments/{appointment_id}/reschedule",
            post(post_reschedule),
        )
        .route(
            "/appointments/{appointment_id}/move-check",
            get(read_move_check),
        )
        .route("/appointments/{appointment_id}/rebook", post(post_rebook))
        .route("/appointments/{appointment_id}/shift", post(post_shift))
        .route(
            "/appointments/{appointment_id}/good-faith-estimate",
            get(read_good_faith_estimate).post(post_good_faith_estimate),
        )
        .route("/appointments/{appointment_id}/arrive", post(mark_arrived))
        .route("/appointments/{appointment_id}/seat", post(seat_patient))
        .route("/appointments/{appointment_id}/check-out", post(check_out))
        .route(
            "/appointments/{appointment_id}/confirm",
            post(confirm_appointment),
        )
        .route(
            "/appointments/{appointment_id}/left-message",
            post(leave_message),
        )
        .route("/appointments/{appointment_id}/no-show", post(mark_no_show))
        .route(
            "/appointments/{appointment_id}/cancel",
            post(cancel_appointment),
        )
        .route(
            "/appointments/{appointment_id}/undo",
            post(undo_appointment_event),
        )
        .route(
            "/appointments/{appointment_id}/events/{event_id}/reliability-excuse",
            post(post_reliability_excuse),
        )
        .route(
            "/appointments/{appointment_id}/deposit",
            post(post_collect_deposit),
        )
        .route(
            "/appointments/{appointment_id}/deposit/apply",
            post(post_apply_deposit),
        )
        .route("/waitlist", get(read_waitlist).post(post_waitlist_entry))
        .route("/tasks", get(read_tasks).post(post_create_staff_task))
        .route("/daily-exceptions", get(read_daily_exceptions))
        .route(
            "/practice/exception-thresholds",
            get(read_exception_thresholds).put(put_exception_thresholds),
        )
        .route("/tasks/{task_id}", get(read_task))
        .route("/tasks/{task_id}/assign", post(post_assign_staff_task))
        .route("/tasks/{task_id}/snooze", post(post_snooze_staff_task))
        .route("/tasks/{task_id}/reopen", post(post_reopen_staff_task))
        .route("/tasks/{task_id}/complete", post(post_complete_staff_task))
        .route("/tasks/{task_id}/cancel", post(post_cancel_staff_task))
        .route("/patients/{patient_id}/tasks", get(read_patient_tasks))
        .route(
            "/patients/{patient_id}/reliability",
            get(read_patient_reliability),
        )
        .route(
            "/workflows/rules",
            get(read_workflow_rules).post(post_create_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/versions",
            get(read_workflow_rule_versions).post(post_save_workflow_rule_version),
        )
        .route(
            "/workflows/rules/{rule_id}/submit",
            post(post_submit_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/activate",
            post(post_activate_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/pause",
            post(post_pause_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/resume",
            post(post_resume_workflow_rule),
        )
        .route(
            "/workflows/rules/{rule_id}/rollback",
            post(post_rollback_workflow_rule),
        )
        .route("/workflows/preview", post(post_preview_workflow_rule))
        .route(
            "/workflows/global-pause",
            post(post_global_automation_pause),
        )
        .route("/workflows/runs", get(read_workflow_runs))
        .route("/workflows/runs/{run_id}", get(read_workflow_run))
        .route("/workflows/approvals", get(read_workflow_approvals))
        .route(
            "/workflows/approvals/{approval_id}/resolve",
            post(post_resolve_workflow_approval),
        )
        .route("/workflows/alerts", get(read_workflow_alerts))
        .route(
            "/workflows/alerts/{alert_id}/acknowledge",
            post(post_acknowledge_workflow_alert),
        )
        .route(
            "/workflows/alerts/{alert_id}/dismiss",
            post(post_dismiss_workflow_alert),
        )
        .route("/workflows/packs/export", post(post_export_rule_pack))
        .route(
            "/workflows/packs/preview-import",
            post(post_preview_rule_pack_import),
        )
        .route("/workflows/packs/import", post(post_import_rule_pack))
        .route(
            "/waitlist/{waitlist_entry_id}/remove",
            post(post_remove_waitlist_entry),
        )
        .route(
            "/waitlist/offers/{offer_id}/accept",
            post(post_accept_waitlist_offer),
        )
        .route(
            "/waitlist/offers/{offer_id}/decline",
            post(post_decline_waitlist_offer),
        )
        .route(
            "/late-cancel-fees/{fee_id}/waive",
            post(post_waive_late_cancel_fee),
        )
        .route(
            "/lab-cases/{lab_case_id}/try-in",
            post(post_lab_case_try_in),
        )
        .route(
            "/lab-cases/{lab_case_id}/patient-contacts",
            post(post_lab_case_patient_contact),
        )
        .route("/charts/{chart_id}/state", get(read_chart_state))
        .route("/charts/{chart_id}/header", get(read_chart_header))
        .route("/charts/{chart_id}/summary", get(read_chart_summary))
        .route(
            "/charts/{chart_id}/referrals",
            get(read_outgoing_referrals).post(post_outgoing_referral),
        )
        .route(
            "/charts/{chart_id}/referrals/{referral_id}/status",
            post(post_outgoing_referral_status),
        )
        .route(
            "/charts/{chart_id}/referrals/{referral_id}/report",
            post(post_specialist_report),
        )
        .route("/charts/{chart_id}/estimate", get(read_chart_estimate))
        .route("/charts/{chart_id}/history", get(read_medical_history))
        .route(
            "/charts/{chart_id}/prescriptions",
            get(read_chart_prescriptions).post(post_prescription),
        )
        .route(
            "/charts/{chart_id}/prescriptions/check",
            post(check_prescription_safety),
        )
        .route(
            "/charts/{chart_id}/prescriptions/{prescription_id}/annotations",
            post(post_prescription_annotation),
        )
        .route("/charts/{chart_id}/notes", get(read_chart_notes))
        .route("/charts/{chart_id}/plan-version", get(read_plan_version))
        .route("/charts/{chart_id}/perio", get(read_current_perio))
        .route("/charts/{chart_id}/perio/exams", get(read_perio_exams))
        .route(
            "/charts/{chart_id}/perio/staging-evidence",
            get(read_staging_evidence),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}",
            get(read_past_perio_exam),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/comparison",
            get(read_perio_comparison),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/export",
            get(export_perio_exam),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/versions",
            get(read_perio_versions),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions",
            post(post_srp_decision),
        )
        .route(
            "/charts/{chart_id}/perio/surface-recession",
            post(post_perio_surface_recession),
        )
        .route("/charts/{chart_id}/perio/print", post(record_perio_print))
        .route("/charts/{chart_id}/entries", get(read_chart_entries))
        .route("/charts/{chart_id}/today-visit", get(read_todays_visit))
        .route(
            "/charts/{chart_id}/procedure-codes",
            get(read_chart_procedure_codes),
        )
        .route(
            "/charts/{chart_id}/planned-items",
            get(read_chart_planned_items),
        )
        .route(
            "/charts/{chart_id}/bookable-plan-items",
            get(read_bookable_plan_items),
        )
        .route(
            "/charts/{chart_id}/booking-history",
            get(read_booking_history),
        )
        .route("/charts/{chart_id}/stops", get(read_chart_stops))
        .route("/charts/{chart_id}/commands", post(post_chart_command))
        .route("/charts/{chart_id}/documents", get(read_chart_documents))
        .route(
            "/charts/{chart_id}/documents/files",
            get(read_unregistered_files),
        )
        .route(
            "/charts/{chart_id}/documents/{document_id}/file",
            get(read_chart_document_file),
        )
        .route("/documents/{document_id}/file", get(read_document_file))
        .route("/api-clients", get(read_api_clients).post(post_api_client))
        .route(
            "/api-clients/{api_client_id}/revoke",
            post(post_revoke_api_client),
        )
        .route("/integrations", get(read_integrations))
        .route(
            "/messaging/outbound-pause",
            get(read_outbound_messaging_pause).put(put_outbound_messaging_pause),
        )
        .route("/diagnostics/snapshot", get(read_diagnostics_snapshot))
        .route(
            "/integrations/{integration_id}/rerun",
            post(post_rerun_integration),
        )
        .route(
            "/integrations/{integration_id}/pause",
            post(post_pause_integration),
        )
        .route(
            "/integrations/{integration_id}/resume",
            post(post_resume_integration),
        )
        .route("/v1/openapi.json", get(read_openapi))
        .route("/v1/sandbox/status", get(read_v1_sandbox_status))
        .route("/v1/production", get(read_v1_production))
        .route(
            "/v1/appointments",
            get(read_v1_appointments).post(post_v1_appointment),
        )
        .route("/v1/payments", post(post_v1_payment))
        .route("/v1/imaging/ingest", post(post_v1_imaging_ingest))
        .route("/v1/integrations", get(read_v1_integrations))
        .route("/offline/heartbeat", post(post_offline_heartbeat))
        .route("/offline/clock-status", get(read_offline_clock_status))
        .route("/offline/commands", get(read_offline_commands))
        .fallback(api_not_found);
    let app = with_api_cache_control(track_routes(refuse_undeclared_queries(
        root.nest("/api", api).with_state(state),
    )));
    let app = match ui_directory {
        Some(directory) => mount_ui(app, directory),
        None => app,
    };
    with_compression(app)
}

const ROUTES_WITH_QUERY_STRUCT: [&str; 46] = [
    "/api/permissions",
    "/api/people",
    "/api/persons",
    "/api/providers",
    "/api/patients/{patient_id}/coverage-order-suggestion",
    "/api/patients/{patient_id}/record-bundle",
    "/api/patients/{patient_id}/tasks",
    "/api/patients/{patient_id}/reliability",
    "/api/outreach/campaign-recipients",
    "/api/patients/{patient_id}/family-statement",
    "/api/day-sheet",
    "/api/reports/{name}",
    "/api/worklists/saved/{worklist_id}/run",
    "/api/day-book",
    "/api/huddle",
    "/api/scorecard",
    "/api/schedule/gap-candidates",
    "/api/schedule/month-openings",
    "/api/openings",
    "/api/appointment-types",
    "/api/booking-providers",
    "/api/booking-openings",
    "/api/appointments/{appointment_id}/move-check",
    "/api/charts/{chart_id}/summary",
    "/api/charts/{chart_id}/estimate",
    "/api/charts/{chart_id}/state",
    "/api/charts/{chart_id}/perio/exams",
    "/api/charts/{chart_id}/bookable-plan-items",
    "/api/charts/{chart_id}/booking-history",
    "/api/offices/{office_id}/closures/preview",
    "/api/waitlist",
    "/api/tasks",
    "/api/daily-exceptions",
    "/api/online-booking/rules",
    "/api/online-booking/openings",
    "/api/online-booking/intake-requests",
    "/api/online-booking/intake-requests/{request_id}/openings",
    "/api/web-staging/submissions",
    "/api/v1/production",
    "/api/v1/appointments",
    "/api/offline/clock-status",
    "/api/offline/commands",
    "/api/workflows/runs",
    "/api/workflows/approvals",
    "/api/workflows/alerts",
    "/api/diagnostics/snapshot",
];

fn with_api_cache_control(routes: Router) -> Router {
    routes.layer(middleware::from_fn(api_cache_control))
}

async fn api_cache_control(request: Request, next: Next) -> Response {
    let is_openapi = request.uri().path() == OPENAPI_PATH;
    let mut response = next.run(request).await;
    if !response.headers().contains_key(header::CACHE_CONTROL) {
        let value = if is_openapi && response.status().is_success() {
            OPENAPI_CACHE_CONTROL
        } else {
            API_DEFAULT_CACHE_CONTROL
        };
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    response
}

fn mount_ui(app: Router, directory: PathBuf) -> Router {
    let assets = Router::new()
        .fallback_service(
            ServeDir::new(directory.join(ASSETS_DIR))
                .append_index_html_on_directories(false)
                .precompressed_br()
                .precompressed_gzip(),
        )
        .layer(middleware::from_fn(asset_cache_control));
    let index = directory.join(INDEX_FILE);
    let spa = Router::new()
        .fallback_service(
            ServeDir::new(directory)
                .precompressed_br()
                .precompressed_gzip()
                .fallback(
                    ServeFile::new(index)
                        .precompressed_br()
                        .precompressed_gzip(),
                ),
        )
        .layer(middleware::from_fn(spa_cache_control));
    app.nest_service("/assets", assets).fallback_service(spa)
}

async fn asset_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(ASSET_IMMUTABLE_CACHE_CONTROL),
        );
    }
    response
}

async fn spa_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(SPA_CACHE_CONTROL),
        );
    }
    response
}

fn with_compression(routes: Router) -> Router {
    let predicate = DefaultPredicate::new()
        .and(NotForContentType::const_new("application/pdf"))
        .and(NotForContentType::const_new("application/octet-stream"))
        .and(NotForContentType::const_new("font/woff2"));
    routes.layer(CompressionLayer::new().compress_when(predicate))
}

fn track_routes(routes: Router) -> Router {
    routes.route_layer(middleware::from_fn(track_route_metrics))
}

async fn track_route_metrics(
    matched: Option<MatchedPath>,
    request: Request,
    next: Next,
) -> Response {
    let route: Arc<str> = match matched {
        Some(path) => Arc::from(format!("{} {}", request.method(), path.as_str())),
        None => crate::metrics::untracked_route(),
    };
    crate::metrics::scope_route(route, next.run(request)).await
}

fn refuse_undeclared_queries(routes: Router) -> Router {
    routes.route_layer(middleware::from_fn(refuse_query_without_struct))
}

async fn refuse_query_without_struct(
    matched: MatchedPath,
    request: Request,
    next: Next,
) -> Response {
    let has_query = request.uri().query().is_some_and(|query| !query.is_empty());
    let reads_query = ROUTES_WITH_QUERY_STRUCT.contains(&matched.as_str());
    let reads_with_get = matches!(*request.method(), Method::GET | Method::HEAD);
    if reads_with_get && has_query && !reads_query {
        return ApiError::MalformedBody.into_response();
    }
    next.run(request).await
}

const SESSION_LOCKED_MESSAGE: &str = "This session is locked. Enter your password to unlock.";

#[derive(Debug)]
enum ApiError {
    Unauthenticated,
    SessionLocked,
    InvalidCredentials,
    AccountLocked,
    SignInDisabled,
    Forbidden,
    Denied(&'static str),
    Refused {
        code: &'static str,
        message: String,
        visit: Option<ReplacementVisit>,
    },
    SlotConflict {
        conflicts: Vec<ReservationConflictPayload>,
        message: String,
        role: Option<payload::ReservationRolePayload>,
        override_allowed: bool,
        other_office_id: Option<String>,
        other_office_name: Option<String>,
        travel_minutes: Option<i64>,
        travel_required: Option<bool>,
    },
    DuplicatePatient {
        candidates: Vec<DuplicateCandidatePayload>,
    },
    EobDisplacesPatientPayments {
        message: String,
        displaced_cents: i64,
    },
    BalanceBillingBlocked {
        message: String,
        procedure_code: String,
        contracted_allowed_cents: i64,
        attempted_cents: i64,
        overridable: bool,
    },
    PredeterminationRequired {
        message: String,
        planned_total_cents: i64,
        threshold_cents: i64,
        overridable: bool,
    },
    ReliabilityRestricted {
        message: String,
        effective_misses: i64,
        restrict_threshold: i64,
        window_months: u32,
        release_hours: Option<i64>,
        override_allowed: bool,
    },
    CloseBlocked {
        blockers: Vec<CloseBlockerPayload>,
    },
    AllergyConflict {
        message: String,
        alerts: Vec<AllergyAlertPayload>,
    },
    PregnancyRiskUnacknowledged {
        message: String,
        warning: PregnancyWarningPayload,
    },
    PerioSiteConflict {
        message: String,
        tooth: u8,
        site: PerioSitePayload,
        committed_depth_mm: Option<u8>,
        attempted_depth_mm: Option<u8>,
        current_revision: i64,
    },
    OfflineClockSkewExceeded {
        office_pc_id: String,
        skew_ms: i64,
        limit_ms: i64,
    },
    PasswordTooShort,
    WrongOldPassword,
    InvalidDate,
    InvalidQuery,
    InvalidQueryParameter(String),
    InvalidPlan,
    InvalidMenuOverlay(String),
    InvalidPerioThresholds(String),
    InvalidAnalyticsGoals(String),
    UnknownTender,
    NotFound,
    UnknownResource(&'static str),
    MalformedBody,
    EmptyIdempotencyKey,
    Conflict(&'static str),
    Internal,
}

impl ApiError {
    fn internal(failure: impl Debug) -> Self {
        eprintln!("internal error: {failure:?}");
        ApiError::Internal
    }

    fn offline_clock_skew_exceeded(office_pc_id: String, skew_ms: i64, limit_ms: i64) -> Self {
        ApiError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        }
    }

    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            ApiError::Unauthenticated => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            ApiError::SessionLocked => (StatusCode::UNAUTHORIZED, "session_locked"),
            ApiError::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            ApiError::AccountLocked => (StatusCode::LOCKED, "account_locked"),
            ApiError::SignInDisabled => (StatusCode::FORBIDDEN, "sign_in_disabled"),
            ApiError::Forbidden | ApiError::Denied(_) => (StatusCode::FORBIDDEN, "forbidden"),
            ApiError::Refused { code, .. } => (StatusCode::CONFLICT, code),
            ApiError::SlotConflict {
                role,
                other_office_id,
                ..
            } => (
                StatusCode::CONFLICT,
                if other_office_id.is_some() {
                    "provider_booked_at_other_office"
                } else if role.is_some() {
                    "resource_already_reserved"
                } else {
                    "slot_conflict"
                },
            ),
            ApiError::DuplicatePatient { .. } => (StatusCode::CONFLICT, "duplicate_patient"),
            ApiError::EobDisplacesPatientPayments { .. } => {
                (StatusCode::CONFLICT, "eob_displaces_patient_payments")
            }
            ApiError::BalanceBillingBlocked { .. } => {
                (StatusCode::CONFLICT, "balance_billing_blocked")
            }
            ApiError::PredeterminationRequired { .. } => {
                (StatusCode::CONFLICT, "predetermination_required")
            }
            ApiError::ReliabilityRestricted { .. } => {
                (StatusCode::CONFLICT, "reliability_prime_time_restricted")
            }
            ApiError::CloseBlocked { .. } => (StatusCode::CONFLICT, "close_blocked"),
            ApiError::AllergyConflict { .. } => (StatusCode::CONFLICT, "allergy_conflict"),
            ApiError::PregnancyRiskUnacknowledged { .. } => {
                (StatusCode::CONFLICT, "pregnancy_risk_unacknowledged")
            }
            ApiError::PerioSiteConflict { .. } => (StatusCode::CONFLICT, "perio_site_conflict"),
            ApiError::OfflineClockSkewExceeded { .. } => {
                (StatusCode::CONFLICT, "offline_clock_skew_exceeded")
            }
            ApiError::PasswordTooShort => (StatusCode::BAD_REQUEST, "password_too_short"),
            ApiError::WrongOldPassword => (StatusCode::BAD_REQUEST, "wrong_old_password"),
            ApiError::InvalidDate => (StatusCode::BAD_REQUEST, "invalid_date"),
            ApiError::InvalidQuery | ApiError::InvalidQueryParameter(_) => {
                (StatusCode::BAD_REQUEST, "invalid_query")
            }
            ApiError::InvalidPlan => (StatusCode::BAD_REQUEST, "invalid_plan"),
            ApiError::InvalidMenuOverlay(_) => (StatusCode::BAD_REQUEST, "invalid_menu_overlay"),
            ApiError::InvalidPerioThresholds(_) => {
                (StatusCode::BAD_REQUEST, "invalid_perio_thresholds")
            }
            ApiError::InvalidAnalyticsGoals(_) => {
                (StatusCode::BAD_REQUEST, "invalid_analytics_goals")
            }
            ApiError::UnknownTender => (StatusCode::BAD_REQUEST, "unknown_tender"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            ApiError::UnknownResource(code) => (StatusCode::NOT_FOUND, code),
            ApiError::MalformedBody => (StatusCode::BAD_REQUEST, "malformed_body"),
            ApiError::EmptyIdempotencyKey => (StatusCode::BAD_REQUEST, "empty_idempotency_key"),
            ApiError::Conflict(code) => (StatusCode::CONFLICT, code),
            ApiError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();
        match self {
            ApiError::SlotConflict {
                conflicts,
                message,
                role,
                override_allowed,
                other_office_id,
                other_office_name,
                travel_minutes,
                travel_required,
            } => {
                let payload = SlotConflictPayload {
                    error: code.to_string(),
                    message: Some(message),
                    role,
                    override_allowed,
                    conflicts,
                    other_office_id,
                    other_office_name,
                    travel_minutes,
                    travel_required,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::DuplicatePatient { candidates } => {
                let payload = DuplicatePatientPayload {
                    error: code.to_string(),
                    message: DUPLICATE_PATIENT_MESSAGE.to_string(),
                    candidates,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::EobDisplacesPatientPayments {
                message,
                displaced_cents,
            } => {
                let payload = EobDisplacesPayload {
                    error: code.to_string(),
                    message,
                    displaced_cents,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::BalanceBillingBlocked {
                message,
                procedure_code,
                contracted_allowed_cents,
                attempted_cents,
                overridable,
            } => {
                let payload = BalanceBillingBlockedPayload {
                    error: code.to_string(),
                    message,
                    code: procedure_code,
                    contracted_allowed_cents,
                    attempted_cents,
                    overridable,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::PredeterminationRequired {
                message,
                planned_total_cents,
                threshold_cents,
                overridable,
            } => {
                let payload = PredeterminationRequiredPayload {
                    error: code.to_string(),
                    message,
                    planned_total_cents,
                    threshold_cents,
                    overridable,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::ReliabilityRestricted {
                message,
                effective_misses,
                restrict_threshold,
                window_months,
                release_hours,
                override_allowed,
            } => {
                let payload = ReliabilityRestrictedPayload {
                    error: code.to_string(),
                    message,
                    effective_misses,
                    restrict_threshold,
                    window_months,
                    release_hours,
                    overridable: override_allowed,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::CloseBlocked { blockers } => {
                let payload = CloseBlockedPayload {
                    error: code.to_string(),
                    message: CLOSE_BLOCKED_MESSAGE.to_string(),
                    override_allowed: true,
                    blockers,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::AllergyConflict { message, alerts } => {
                let payload = AllergyConflictPayload {
                    error: code.to_string(),
                    message,
                    alerts,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::PregnancyRiskUnacknowledged { message, warning } => {
                let payload = PregnancyRiskConflictPayload {
                    error: code.to_string(),
                    message,
                    warning,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::PerioSiteConflict {
                message,
                tooth,
                site,
                committed_depth_mm,
                attempted_depth_mm,
                current_revision,
            } => {
                let payload = PerioSiteConflictPayload {
                    error: code.to_string(),
                    message,
                    tooth,
                    site,
                    committed_depth_mm,
                    attempted_depth_mm,
                    current_revision,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::OfflineClockSkewExceeded {
                office_pc_id,
                skew_ms,
                limit_ms,
            } => {
                let message =
                    prakari::offline_clock::skew_refusal_sentence(&office_pc_id, skew_ms, limit_ms);
                let payload = OfflineClockSkewExceededPayload {
                    error: code.to_string(),
                    message,
                    office_pc_id,
                    skew_ms,
                    limit_ms,
                };
                (status, Json(payload)).into_response()
            }
            ApiError::Refused { message, visit, .. } => match visit {
                Some(visit) => {
                    let payload = ReplacementStillBookedPayload {
                        error: code.to_string(),
                        message: Some(message),
                        date: visit.date,
                        starts_local: visit.starts_local,
                        ends_local: visit.ends_local,
                    };
                    (status, Json(payload)).into_response()
                }
                None => {
                    let payload = ErrorPayload {
                        error: code.to_string(),
                        message: Some(message),
                    };
                    (status, Json(payload)).into_response()
                }
            },
            ApiError::InvalidQueryParameter(message)
            | ApiError::InvalidMenuOverlay(message)
            | ApiError::InvalidPerioThresholds(message)
            | ApiError::InvalidAnalyticsGoals(message) => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(message),
                };
                (status, Json(payload)).into_response()
            }
            ApiError::Denied(message) => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(message.to_string()),
                };
                (status, Json(payload)).into_response()
            }
            ApiError::SessionLocked => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: Some(SESSION_LOCKED_MESSAGE.to_string()),
                };
                (status, Json(payload)).into_response()
            }
            _ => {
                let payload = ErrorPayload {
                    error: code.to_string(),
                    message: None,
                };
                (status, Json(payload)).into_response()
            }
        }
    }
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(session::token_in)
}

struct Authenticated<const REPORT: bool = false> {
    user_id: String,
    session_id: String,
}

type ReportAuthenticated = Authenticated<true>;

impl<const REPORT: bool> FromRequestParts<AppState> for Authenticated<REPORT> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(token) = session_token(&parts.headers) else {
            return Err(ApiError::Unauthenticated);
        };
        let (user_id, session_id) = match state.sessions.check(token) {
            SessionStatus::Active {
                user_id,
                session_id,
            } => (user_id, session_id),
            SessionStatus::Locked { .. } => return Err(ApiError::SessionLocked),
            SessionStatus::Expired(expired_id) => {
                let end_idle = move |db: &prakari::db::Db| {
                    let _ = prakari::sessions::end_session_system(
                        db,
                        &expired_id,
                        prakari::sessions::SystemEndReason::Idle,
                    );
                };
                let _ = if REPORT {
                    state.store.report_write(end_idle).await
                } else {
                    state.store.call(end_idle).await
                };
                return Err(ApiError::Unauthenticated);
            }
            SessionStatus::Missing => return Err(ApiError::Unauthenticated),
        };
        let checked = user_id.clone();
        let check = move |db: &prakari::db::Db| prakari::users::sign_in(db, &checked);
        let signed_in = state
            .store
            .read_auth(REPORT, check)
            .await
            .map_err(ApiError::internal)?;
        match signed_in {
            Ok(_) => Ok(Authenticated {
                user_id,
                session_id,
            }),
            Err(SignInError::Database(failure)) => Err(ApiError::internal(failure)),
            Err(_) => {
                state.sessions.close_user(&user_id);
                Err(ApiError::Unauthenticated)
            }
        }
    }
}

async fn read_mode(State(app): State<AppState>) -> Json<ModePayload> {
    Json(app.mode.into())
}

async fn read_tls_status(State(app): State<AppState>) -> Json<TlsStatusPayload> {
    let payload = match &app.tls {
        Some(runtime) => runtime.status_payload(),
        None => tls::disabled_status_payload(),
    };
    Json(payload)
}

async fn api_not_found() -> ApiError {
    ApiError::NotFound
}

fn parse_query<T: DeserializeOwned>(query: &str) -> Result<T, ApiError> {
    let uri: Uri = format!("/?{query}")
        .parse()
        .map_err(|_| ApiError::MalformedBody)?;
    Query::<T>::try_from_uri(&uri)
        .map(|Query(parsed)| parsed)
        .map_err(|_| ApiError::MalformedBody)
}

struct Params<T>(T);

impl<T: DeserializeOwned> FromRequestParts<AppState> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        parse_query(parts.uri.query().unwrap_or("")).map(Params)
    }
}

fn repeated_query_values(query: Option<&str>, name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let Some(query) = query else {
        return values;
    };
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if form_decode(key) == name {
            values.push(form_decode(value));
        }
    }
    values
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

fn form_decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let input = text.as_bytes();
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'+' => {
                bytes.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < input.len() => {
                match (hex_value(input[index + 1]), hex_value(input[index + 2])) {
                    (Some(high), Some(low)) => {
                        bytes.push(high << 4 | low);
                        index += 3;
                    }
                    _ => {
                        bytes.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                bytes.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn payload_hash<T: Serialize>(value: &T) -> Result<String, ApiError> {
    let text = serde_json::to_string(value).map_err(ApiError::internal)?;
    Ok(sha256_hex(text.as_bytes()))
}

fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}${}.{:02}", magnitude / 100, magnitude % 100)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfficeQuery {
    office_id: String,
}

#[derive(Debug)]
struct ReplacementVisit {
    date: String,
    starts_local: String,
    ends_local: String,
}

fn refusal(code: &'static str, message: &'static str) -> ApiError {
    ApiError::Refused {
        code,
        message: message.to_string(),
        visit: None,
    }
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

fn zone_failure(failure: ZoneError) -> ApiError {
    match failure {
        ZoneError::UnknownOffice | ZoneError::UnknownPractice => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

fn clinical_failure(failure: ClinicalError) -> ApiError {
    match failure {
        ClinicalError::UnknownChart
        | ClinicalError::UnknownPlan
        | ClinicalError::ItemOnAnotherChart
        | ClinicalError::UnknownReference(_) => ApiError::NotFound,
        ClinicalError::PlanVisitOutOfRange | ClinicalError::AfterPlanViewNeedsSeveralVisits => {
            ApiError::InvalidPlan
        }
        ClinicalError::Zone(failure) => zone_failure(failure),
        ClinicalError::Database(failure) => ApiError::internal(failure),
        other => ApiError::internal(other),
    }
}

fn chart_read_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::Clinical(failure) => clinical_failure(failure),
        CommandError::Zone(failure) => zone_failure(failure),
        CommandError::Document(failure) => document_refusal(failure),
        other => ApiError::internal(other),
    }
}
