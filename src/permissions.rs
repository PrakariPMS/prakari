use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDateTime;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::perio::PerioSite;
use crate::users;

const TEMPLATE_VERSION: i64 = 1;
pub const FRONT_DESK_TEMPLATE: &str = "fd";
pub const AGENT_TEMPLATE: &str = "agent_read_only";
pub const OWNER_TEMPLATE: &str = "own";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    PatientView,
    PatientEdit,
    PatientMerge,
    ScheduleView,
    ScheduleBook,
    ChartViewSummary,
    ChartView,
    ChartRecord,
    ChartComplete,
    ChartCorrectOwn,
    ChartCorrectAny,
    PlanWrite,
    NoteView,
    NoteWrite,
    NoteSign,
    MoneyViewLedger,
    MoneyCharge,
    MoneyReceive,
    MoneyDeposit,
    MoneyAdjust,
    MoneyReverseOwn,
    MoneyReverseAny,
    MoneyClosePeriod,
    MoneyRefund,
    ClaimView,
    ClaimPrepare,
    ClaimAdjudicate,
    ClaimPostPayment,
    ReportOwnProduction,
    ReportProduction,
    ReportFinancial,
    SetupOffice,
    SetupCatalog,
    SetupFees,
    UsersManage,
    SecurityAdmin,
    SecurityAuditView,
    PhiViewIdentifiers,
    PhiExport,
    ImportRun,
    BreakglassUse,
    BreakglassReview,
    ScheduleFlow,
    ScheduleHoursOwn,
}

impl Permission {
    pub const ALL: [Permission; 44] = [
        Permission::PatientView,
        Permission::PatientEdit,
        Permission::PatientMerge,
        Permission::ScheduleView,
        Permission::ScheduleBook,
        Permission::ChartViewSummary,
        Permission::ChartView,
        Permission::ChartRecord,
        Permission::ChartComplete,
        Permission::ChartCorrectOwn,
        Permission::ChartCorrectAny,
        Permission::PlanWrite,
        Permission::NoteView,
        Permission::NoteWrite,
        Permission::NoteSign,
        Permission::MoneyViewLedger,
        Permission::MoneyCharge,
        Permission::MoneyReceive,
        Permission::MoneyDeposit,
        Permission::MoneyAdjust,
        Permission::MoneyReverseOwn,
        Permission::MoneyReverseAny,
        Permission::MoneyClosePeriod,
        Permission::MoneyRefund,
        Permission::ClaimView,
        Permission::ClaimPrepare,
        Permission::ClaimAdjudicate,
        Permission::ClaimPostPayment,
        Permission::ReportOwnProduction,
        Permission::ReportProduction,
        Permission::ReportFinancial,
        Permission::SetupOffice,
        Permission::SetupCatalog,
        Permission::SetupFees,
        Permission::UsersManage,
        Permission::SecurityAdmin,
        Permission::SecurityAuditView,
        Permission::PhiViewIdentifiers,
        Permission::PhiExport,
        Permission::ImportRun,
        Permission::BreakglassUse,
        Permission::BreakglassReview,
        Permission::ScheduleFlow,
        Permission::ScheduleHoursOwn,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::PatientView => "patient.view",
            Permission::PatientEdit => "patient.edit",
            Permission::PatientMerge => "patient.merge",
            Permission::ScheduleView => "schedule.view",
            Permission::ScheduleBook => "schedule.book",
            Permission::ScheduleFlow => "schedule.flow",
            Permission::ScheduleHoursOwn => "schedule.hours_own",
            Permission::ChartViewSummary => "chart.view_summary",
            Permission::ChartView => "chart.view",
            Permission::ChartRecord => "chart.record",
            Permission::ChartComplete => "chart.complete",
            Permission::ChartCorrectOwn => "chart.correct_own",
            Permission::ChartCorrectAny => "chart.correct_any",
            Permission::PlanWrite => "plan.write",
            Permission::NoteView => "note.view",
            Permission::NoteWrite => "note.write",
            Permission::NoteSign => "note.sign",
            Permission::MoneyViewLedger => "money.view_ledger",
            Permission::MoneyCharge => "money.charge",
            Permission::MoneyReceive => "money.receive",
            Permission::MoneyDeposit => "money.deposit",
            Permission::MoneyAdjust => "money.adjust",
            Permission::MoneyReverseOwn => "money.reverse_own",
            Permission::MoneyReverseAny => "money.reverse_any",
            Permission::MoneyClosePeriod => "money.close_period",
            Permission::MoneyRefund => "money.refund",
            Permission::ClaimView => "claim.view",
            Permission::ClaimPrepare => "claim.prepare",
            Permission::ClaimAdjudicate => "claim.adjudicate",
            Permission::ClaimPostPayment => "claim.post_payment",
            Permission::ReportOwnProduction => "report.own_production",
            Permission::ReportProduction => "report.production",
            Permission::ReportFinancial => "report.financial",
            Permission::SetupOffice => "setup.office",
            Permission::SetupCatalog => "setup.catalog",
            Permission::SetupFees => "setup.fees",
            Permission::UsersManage => "users.manage",
            Permission::SecurityAdmin => "security.admin",
            Permission::SecurityAuditView => "security.audit_view",
            Permission::PhiViewIdentifiers => "phi.view_identifiers",
            Permission::PhiExport => "phi.export",
            Permission::ImportRun => "import.run",
            Permission::BreakglassUse => "breakglass.use",
            Permission::BreakglassReview => "breakglass.review",
        }
    }

    pub fn parse(text: &str) -> Option<Permission> {
        Permission::ALL
            .into_iter()
            .find(|permission| permission.as_str() == text)
    }

    pub fn is_practice_wide(self) -> bool {
        matches!(
            self,
            Permission::PatientMerge
                | Permission::MoneyClosePeriod
                | Permission::SetupFees
                | Permission::UsersManage
                | Permission::SecurityAdmin
                | Permission::SecurityAuditView
                | Permission::ImportRun
                | Permission::PhiExport
        )
    }

    fn any_author(self) -> Option<Permission> {
        match self {
            Permission::ChartCorrectOwn => Some(Permission::ChartCorrectAny),
            Permission::MoneyReverseOwn => Some(Permission::MoneyReverseAny),
            _ => None,
        }
    }

    fn implied_by(self) -> Option<Permission> {
        match self {
            Permission::ChartViewSummary => Some(Permission::ChartView),
            Permission::ChartCorrectOwn => Some(Permission::ChartCorrectAny),
            Permission::MoneyReverseOwn => Some(Permission::MoneyReverseAny),
            Permission::ReportOwnProduction => Some(Permission::ReportProduction),
            Permission::ScheduleHoursOwn => Some(Permission::SetupOffice),
            _ => None,
        }
    }
}

impl FromSql for Permission {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        Permission::parse(text).ok_or_else(|| {
            FromSqlError::Other(format!("permission outside the closed list: {text}").into())
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access<'a> {
    pub permission: Permission,
    pub office_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Original<'a> {
    ChartStream {
        stream_type: &'a str,
        stream_id: &'a str,
    },
    ChartCommand(&'a str),
    PerioSites {
        exam_id: &'a str,
        places: &'a [(u8, PerioSite)],
        teeth: &'a [u8],
    },
    JournalEntry(&'a str),
}

pub const SECURITY_ADMIN: Access = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

pub const PERMISSION_MAP: &[(&str, Permission)] = &[
    ("accept_clock", Permission::SecurityAdmin),
    ("create_person", Permission::PatientEdit),
    ("create_patient", Permission::PatientEdit),
    ("merge_patients", Permission::PatientMerge),
    ("set_responsible_party", Permission::PatientEdit),
    ("set_person_details", Permission::PatientEdit),
    ("record_person_deceased", Permission::PatientEdit),
    ("add_contact_point", Permission::PatientEdit),
    ("end_contact_point", Permission::PatientEdit),
    ("record_messaging_consent", Permission::PatientEdit),
    ("queue_patient_message", Permission::PatientEdit),
    ("queue_patient_message_with_dedup", Permission::PatientEdit),
    ("set_provider_of_record", Permission::PatientEdit),
    ("set_treatment_follow_up_owner", Permission::PatientEdit),
    ("set_recall_plan", Permission::PatientEdit),
    ("set_patient_recall", Permission::PatientEdit),
    ("set_patient_referral", Permission::PatientEdit),
    ("set_outreach_stop", Permission::PatientEdit),
    ("record_recall_contact", Permission::PatientEdit),
    ("set_communication_preference", Permission::PatientEdit),
    ("set_marketing_opt_out", Permission::PatientEdit),
    ("send_marketing_message", Permission::PatientEdit),
    ("file_signed_form", Permission::PatientEdit),
    ("record_hipaa_refusal", Permission::PatientEdit),
    ("register_patient", Permission::PatientEdit),
    ("add_coverage", Permission::PatientEdit),
    ("scan_insurance_card", Permission::PatientEdit),
    ("record_predetermination", Permission::PatientEdit),
    ("record_predetermination_answering", Permission::PatientEdit),
    (
        "record_predetermination_with_items",
        Permission::PatientEdit,
    ),
    ("import_remittance", Permission::ClaimAdjudicate),
    ("request_predetermination", Permission::PatientEdit),
    ("record_verification", Permission::PatientEdit),
    ("correct_annual_max_accumulator", Permission::PatientEdit),
    ("book_appointment", Permission::ScheduleBook),
    ("book_typed_appointment", Permission::ScheduleBook),
    ("book_typed_with_plan_items", Permission::ScheduleBook),
    (
        "book_typed_with_plan_items_override",
        Permission::ScheduleBook,
    ),
    ("book_typed_with_overrides", Permission::ScheduleBook),
    ("reschedule_appointment", Permission::ScheduleBook),
    ("shift_provider_day", Permission::ScheduleBook),
    ("give_good_faith_estimate", Permission::ScheduleBook),
    ("reschedule_typed_appointment", Permission::ScheduleBook),
    ("reschedule_typed_with_reason", Permission::ScheduleBook),
    ("reschedule_typed_with_options", Permission::ScheduleBook),
    ("set_reliability_event_excuse", Permission::ScheduleBook),
    ("rebook_appointment", Permission::ScheduleBook),
    ("rebook_typed_appointment", Permission::ScheduleBook),
    ("rebook_typed_with_override", Permission::ScheduleBook),
    ("attach_to_appointment", Permission::ScheduleBook),
    ("confirm_appointment", Permission::ScheduleBook),
    ("leave_message", Permission::ScheduleBook),
    ("mark_no_show", Permission::ScheduleBook),
    ("cancel_appointment", Permission::ScheduleBook),
    ("cancel_appointment_for", Permission::ScheduleBook),
    ("cancel_appointment_detail", Permission::ScheduleBook),
    ("undo_appointment_event", Permission::ScheduleBook),
    ("add_waitlist_entry", Permission::ScheduleBook),
    ("remove_waitlist_entry", Permission::ScheduleBook),
    ("accept_waitlist_offer", Permission::ScheduleBook),
    ("decline_waitlist_offer", Permission::ScheduleBook),
    ("submit_web_intake_request", Permission::ScheduleBook),
    ("accept_web_intake_request", Permission::PatientEdit),
    ("decline_web_intake_request", Permission::ScheduleBook),
    ("create_online_booking", Permission::ScheduleBook),
    (
        "process_web_submission_match_person",
        Permission::PatientEdit,
    ),
    (
        "process_web_submission_create_patient",
        Permission::PatientEdit,
    ),
    ("decline_web_submission", Permission::PatientEdit),
    ("mark_arrived", Permission::ScheduleFlow),
    ("seat_patient", Permission::ScheduleFlow),
    ("check_out", Permission::ScheduleFlow),
    ("record_finding", Permission::ChartRecord),
    ("set_show_primary_teeth", Permission::ChartRecord),
    ("undo_show_primary_teeth", Permission::ChartRecord),
    ("resolve_finding", Permission::ChartRecord),
    ("record_perio_exam", Permission::ChartRecord),
    ("record_perio_readings", Permission::ChartRecord),
    ("add_perio_readings", Permission::ChartRecord),
    ("stage_perio_exam", Permission::ChartRecord),
    ("finish_perio_exam", Permission::ChartRecord),
    ("record_bone_loss", Permission::ChartRecord),
    ("carry_forward_perio_exam", Permission::ChartRecord),
    ("record_perio_surface_recession", Permission::ChartRecord),
    ("record_perio_readings_reporting", Permission::ChartRecord),
    ("add_perio_readings_reporting", Permission::ChartRecord),
    ("record_allergy", Permission::ChartRecord),
    ("record_medication", Permission::ChartRecord),
    ("record_problem", Permission::ChartRecord),
    ("record_risk_flag", Permission::ChartRecord),
    ("record_vital_sign", Permission::ChartRecord),
    ("send_lab_case", Permission::ChartRecord),
    ("advance_lab_case", Permission::ChartRecord),
    ("receive_lab_case", Permission::ChartRecord),
    ("record_lab_invoice", Permission::ChartRecord),
    ("convert_lab_case_to_try_in", Permission::ScheduleBook),
    ("record_lab_case_patient_contact", Permission::PatientEdit),
    ("link_lab_case_visit", Permission::ChartRecord),
    ("premed_taken", Permission::ChartRecord),
    ("review_history", Permission::ChartRecord),
    ("acknowledge_history", Permission::ChartRecord),
    ("register_document", Permission::ChartRecord),
    ("ingest_image", Permission::ChartRecord),
    ("sync_imaging_drop", Permission::ChartRecord),
    ("copy_imported_fact", Permission::ChartRecord),
    ("complete_procedure", Permission::ChartComplete),
    ("revise_procedure", Permission::ChartCorrectOwn),
    ("revise_procedure_target", Permission::ChartCorrectOwn),
    ("revise_missing_reason", Permission::ChartCorrectOwn),
    ("revise_finding", Permission::ChartCorrectOwn),
    ("revise_perio_exam", Permission::ChartCorrectOwn),
    ("enter_in_error", Permission::ChartCorrectOwn),
    ("undo", Permission::ChartCorrectOwn),
    ("save_plan_version", Permission::PlanWrite),
    ("add_chart_plan_items", Permission::PlanWrite),
    ("undo_plan_entry", Permission::ChartCorrectOwn),
    ("accept_plan_item", Permission::PlanWrite),
    ("accept_plan_item_deciding", Permission::PlanWrite),
    ("decline_plan_item", Permission::PlanWrite),
    ("decline_plan_item_deciding", Permission::PlanWrite),
    ("set_plan_item_referred", Permission::PlanWrite),
    ("set_plan_phase_target", Permission::PlanWrite),
    ("link_plan_alternatives", Permission::PlanWrite),
    ("decide_srp_recommendation", Permission::PlanWrite),
    ("store_estimate", Permission::PlanWrite),
    ("add_note_revision", Permission::NoteWrite),
    ("sign_note", Permission::NoteSign),
    ("write_prescription", Permission::NoteSign),
    ("annotate_prescription", Permission::ChartRecord),
    ("post_charge", Permission::MoneyCharge),
    ("post_charges", Permission::MoneyCharge),
    ("enrol_membership", Permission::MoneyCharge),
    ("post_receipt", Permission::MoneyReceive),
    ("apply_patient_credit", Permission::MoneyReceive),
    ("apply_credit", Permission::MoneyReceive),
    ("take_payment", Permission::MoneyReceive),
    ("unapply_allocation", Permission::MoneyReceive),
    ("set_up_payment_plan", Permission::MoneyReceive),
    ("end_payment_plan", Permission::MoneyReceive),
    ("collect_appointment_deposit", Permission::MoneyReceive),
    ("apply_appointment_deposit", Permission::MoneyReceive),
    ("refund_receipt", Permission::MoneyRefund),
    ("post_deposit", Permission::MoneyDeposit),
    ("post_patient_adjustment", Permission::MoneyAdjust),
    ("reverse_entry", Permission::MoneyReverseOwn),
    ("reverse_entry_today", Permission::MoneyReverseOwn),
    ("close_period", Permission::MoneyClosePeriod),
    ("close_the_books", Permission::MoneyClosePeriod),
    ("reopen_period", Permission::MoneyClosePeriod),
    ("waive_late_cancel_fee", Permission::MoneyClosePeriod),
    ("create_claim", Permission::ClaimPrepare),
    ("create_claim_with_documents", Permission::ClaimPrepare),
    ("attach_claim_documents", Permission::ClaimPrepare),
    ("submit_claim_paper", Permission::ClaimPrepare),
    ("submit_claim_clearinghouse", Permission::ClaimPrepare),
    ("submit_claim_paper_with_override", Permission::ClaimPrepare),
    (
        "submit_claim_clearinghouse_with_override",
        Permission::ClaimPrepare,
    ),
    ("adjudicate_claim", Permission::ClaimAdjudicate),
    (
        "adjudicate_claim_with_override",
        Permission::ClaimAdjudicate,
    ),
    ("close_claim", Permission::ClaimAdjudicate),
    ("discard_claim", Permission::ClaimPrepare),
    ("replace_claim", Permission::ClaimPrepare),
    ("reject_claim", Permission::ClaimPrepare),
    ("deny_claim", Permission::ClaimAdjudicate),
    ("post_insurance_receipt", Permission::ClaimPostPayment),
    ("post_recoupment", Permission::ClaimPostPayment),
    ("unpost_carrier_payment", Permission::ClaimPostPayment),
    ("apply_carrier_payment", Permission::ClaimPostPayment),
    ("post_eob", Permission::ClaimAdjudicate),
    ("post_eob_with_displacement", Permission::ClaimAdjudicate),
    ("post_eob_with_override", Permission::ClaimAdjudicate),
    ("create_patient_claim", Permission::ClaimPrepare),
    ("create_patient_claim_detail", Permission::ClaimPrepare),
    ("reconcile", Permission::ClaimPrepare),
    ("create_building", Permission::SetupOffice),
    ("create_office", Permission::SetupOffice),
    ("set_operatory_hidden", Permission::SetupOffice),
    ("set_operatory_kind", Permission::SetupOffice),
    ("set_provider_hidden", Permission::SetupOffice),
    ("set_provider_role", Permission::SetupOffice),
    ("set_provider_user", Permission::SetupOffice),
    ("rerun_unsynced_records", Permission::SetupOffice),
    ("pause_integration", Permission::SetupOffice),
    ("set_outbound_messaging_pause", Permission::SetupOffice),
    ("resume_integration", Permission::SetupOffice),
    ("set_hours", Permission::ScheduleHoursOwn),
    ("close_office_day", Permission::SetupCatalog),
    ("confirm_edition", Permission::SetupCatalog),
    ("set_appointment_type_booking", Permission::SetupCatalog),
    ("set_appointment_type_emergency", Permission::SetupCatalog),
    (
        "set_appointment_type_procedure_code",
        Permission::SetupCatalog,
    ),
    ("set_appointment_type_operatory", Permission::SetupCatalog),
    ("set_office_production_goal", Permission::SetupCatalog),
    ("set_office_billing_config", Permission::SetupOffice),
    ("set_fee", Permission::SetupCatalog),
    ("set_provider_plan_network", Permission::SetupCatalog),
    ("set_plan_office_fee_schedule", Permission::SetupCatalog),
    ("create_dhmo_plan", Permission::SetupCatalog),
    ("set_lab", Permission::SetupCatalog),
    ("set_referral_source", Permission::SetupCatalog),
    ("set_referral_provider", Permission::SetupCatalog),
    ("create_outgoing_referral", Permission::PlanWrite),
    ("update_outgoing_referral_status", Permission::ChartRecord),
    ("file_specialist_report", Permission::ChartRecord),
    ("record_incoming_referral", Permission::PatientEdit),
    ("create_staff_task", Permission::PatientEdit),
    ("assign_staff_task", Permission::PatientEdit),
    ("snooze_staff_task", Permission::PatientEdit),
    ("reopen_staff_task", Permission::PatientEdit),
    ("complete_staff_task", Permission::PatientEdit),
    ("cancel_staff_task", Permission::PatientEdit),
    ("acknowledge_workflow_alert", Permission::PatientView),
    ("dismiss_workflow_alert", Permission::PatientView),
    ("create_workflow_rule_draft", Permission::SetupOffice),
    ("save_workflow_rule_version", Permission::SetupOffice),
    ("submit_rule_for_approval", Permission::SetupOffice),
    ("approve_and_activate_rule_version", Permission::SetupOffice),
    ("pause_workflow_rule", Permission::SetupOffice),
    ("resume_workflow_rule", Permission::SetupOffice),
    ("rollback_workflow_rule_version", Permission::SetupOffice),
    ("set_global_automation_pause", Permission::SetupOffice),
    ("resolve_workflow_approval", Permission::SetupOffice),
    ("import_rule_pack", Permission::SetupOffice),
    ("send_consult_report", Permission::NoteWrite),
    ("set_holiday", Permission::SetupCatalog),
    ("remove_holiday", Permission::SetupCatalog),
    ("set_practice_policies", Permission::SetupCatalog),
    ("set_command_menu_overlay", Permission::SetupCatalog),
    ("set_perio_thresholds", Permission::SetupCatalog),
    ("set_analytics_goals", Permission::SetupOffice),
    ("set_reliability_policy", Permission::SetupOffice),
    ("set_exception_thresholds", Permission::SetupOffice),
    ("create_saved_worklist", Permission::ScheduleView),
    ("update_saved_worklist", Permission::ScheduleView),
    ("retire_saved_worklist", Permission::ScheduleView),
    ("set_worklist_batch_policy", Permission::SetupOffice),
    ("execute_worklist_batch", Permission::PatientEdit),
    ("set_online_booking_rule", Permission::SetupCatalog),
    ("create_recall_type", Permission::SetupCatalog),
    ("set_recall_type_active", Permission::SetupCatalog),
    ("set_recall_type_triggers", Permission::SetupCatalog),
    ("create_user", Permission::UsersManage),
    ("set_password", Permission::UsersManage),
    ("set_password_with_hash", Permission::UsersManage),
    ("assign_role", Permission::UsersManage),
    ("end_role", Permission::UsersManage),
    ("deactivate_user", Permission::UsersManage),
    ("undo_deactivation", Permission::UsersManage),
    ("reactivate_user", Permission::UsersManage),
    ("clear_second_factor", Permission::UsersManage),
    ("end_session", Permission::UsersManage),
    ("add_override", Permission::SecurityAdmin),
    ("edit_role", Permission::SecurityAdmin),
    ("acknowledge_conflict", Permission::SecurityAdmin),
    ("set_idle_lock_minutes", Permission::SecurityAdmin),
    ("create_api_client", Permission::SecurityAdmin),
    ("revoke_api_client", Permission::SecurityAdmin),
    ("record_heartbeat", Permission::SecurityAdmin),
    ("open_breakglass", Permission::BreakglassUse),
    ("review_breakglass", Permission::BreakglassReview),
    ("undo_breakglass_review", Permission::BreakglassReview),
    ("import_opening_balance", Permission::ImportRun),
    ("import_historical_lines", Permission::ImportRun),
    ("import_external_chart", Permission::ImportRun),
    ("import_historical_claim", Permission::ImportRun),
    ("import_bundle_procedure_codes", Permission::ImportRun),
    ("import_bundle_fee_schedules", Permission::ImportRun),
    ("import_bundle_fee_schedule_defaults", Permission::ImportRun),
    ("import_bundle_fees", Permission::ImportRun),
    ("import_bundle_providers", Permission::ImportRun),
    ("import_bundle_operatories", Permission::ImportRun),
    ("import_bundle_patients", Permission::ImportRun),
    ("import_bundle_responsible_parties", Permission::ImportRun),
    ("import_bundle_insurance_carriers", Permission::ImportRun),
    ("import_bundle_insurance_plans", Permission::ImportRun),
    ("import_bundle_patient_coverages", Permission::ImportRun),
    ("import_bundle_appointment_types", Permission::ImportRun),
    ("import_bundle_availability", Permission::ImportRun),
    ("import_bundle_appointments", Permission::ImportRun),
    ("import_bundle_procedures", Permission::ImportRun),
    ("import_bundle_treatment_plans", Permission::ImportRun),
    ("import_bundle_clinical_notes", Permission::ImportRun),
    ("import_bundle_perio_exams", Permission::ImportRun),
    ("import_bundle_documents", Permission::ImportRun),
    ("import_bundle_claims", Permission::ImportRun),
    ("import_bundle_recall_types", Permission::ImportRun),
    ("import_bundle_patient_recalls", Permission::ImportRun),
    ("import_bundle_terminations", Permission::ImportRun),
    ("practice_export", Permission::PhiExport),
    ("record_export", Permission::PhiExport),
];

pub const READ_PERMISSION_MAP: &[(&str, Permission)] = &[
    ("search_people", Permission::PatientView),
    ("search_matching_people", Permission::PatientView),
    ("search_persons", Permission::PatientView),
    ("registration_view", Permission::PatientView),
    ("patient_forms", Permission::PatientView),
    ("signed_form_file", Permission::PatientView),
    ("unfiled_form_files", Permission::PatientEdit),
    ("unfiled_form_files_up_to", Permission::PatientEdit),
    ("unfiled_card_files", Permission::PatientEdit),
    ("unfiled_card_files_up_to", Permission::PatientEdit),
    ("coverage_card_file", Permission::PatientView),
    ("suggest_coverage_order", Permission::PatientView),
    ("patient_by_id", Permission::PatientView),
    ("preview_patient_merge", Permission::PatientMerge),
    ("preview_patient_merge", Permission::PatientView),
    ("person_contact_points", Permission::PatientView),
    ("person_messaging_consent_history", Permission::PatientView),
    ("current_messaging_consent", Permission::PatientView),
    ("day_book", Permission::ScheduleView),
    ("morning_huddle", Permission::ScheduleView),
    ("practice_scorecard", Permission::ReportProduction),
    ("practice_scorecard_trends", Permission::ReportProduction),
    ("matching_gap_candidates", Permission::ScheduleView),
    ("month_open_slot_counts", Permission::ScheduleView),
    ("closure_preview", Permission::ScheduleView),
    ("day_sheet", Permission::ReportProduction),
    ("day_sheet", Permission::ReportFinancial),
    ("todays_visit", Permission::ScheduleView),
    ("appointment_labels", Permission::ScheduleView),
    ("appointment_types", Permission::ScheduleView),
    ("booking_providers", Permission::ScheduleView),
    ("office_providers", Permission::ScheduleView),
    ("booking_openings", Permission::ScheduleView),
    ("recall_openings", Permission::ScheduleView),
    ("check_move", Permission::ScheduleBook),
    ("good_faith_estimate", Permission::ScheduleBook),
    ("good_faith_estimate", Permission::PatientView),
    ("cancelled_list", Permission::ScheduleView),
    ("cancelled_visits", Permission::ScheduleView),
    ("list_waitlist", Permission::ScheduleView),
    ("patient_reliability", Permission::ScheduleView),
    ("online_booking_openings", Permission::ScheduleView),
    ("list_web_intake_requests", Permission::PatientEdit),
    ("list_web_intake_requests", Permission::ScheduleBook),
    ("web_intake_request_openings", Permission::ScheduleBook),
    ("list_web_submissions", Permission::PatientView),
    ("get_web_submission", Permission::PatientView),
    ("list_tasks", Permission::ScheduleView),
    ("read_domain_events", Permission::ScheduleView),
    ("list_mcp_subscriptions", Permission::ScheduleView),
    ("poll_subscription_events", Permission::ScheduleView),
    ("list_mcp_dead_letters", Permission::SetupOffice),
    ("list_workflow_runs", Permission::SetupOffice),
    ("get_workflow_run", Permission::SetupOffice),
    ("list_workflow_rules", Permission::SetupOffice),
    ("list_workflow_rule_versions", Permission::SetupOffice),
    ("list_workflow_approvals", Permission::SetupOffice),
    ("preview_workflow_rule", Permission::SetupOffice),
    ("export_rule_pack", Permission::SetupOffice),
    ("preview_rule_pack_import", Permission::SetupOffice),
    ("list_workflow_alerts", Permission::ScheduleView),
    ("list_patient_tasks", Permission::ScheduleView),
    ("list_patient_tasks", Permission::PatientView),
    ("get_task", Permission::ScheduleView),
    ("get_task", Permission::PatientView),
    ("daily_exceptions", Permission::ScheduleView),
    ("list_saved_worklists", Permission::ScheduleView),
    ("run_saved_worklist", Permission::ScheduleView),
    ("export_saved_worklist_csv", Permission::ScheduleView),
    ("preview_worklist_batch", Permission::ScheduleView),
    ("preview_worklist_batch", Permission::PatientView),
    ("preview_worklist_batch", Permission::PatientEdit),
    ("find_openings", Permission::ScheduleView),
    ("short_notice", Permission::ScheduleView),
    ("due_recall", Permission::ScheduleView),
    ("due_recall_unbooked", Permission::ScheduleView),
    ("recall_due_by_type", Permission::ScheduleView),
    ("marketing_campaign_recipients", Permission::ScheduleView),
    ("appointment_reminder_target", Permission::ScheduleView),
    ("lab_cases_by_delivery_date", Permission::ScheduleView),
    ("allergy_status", Permission::ChartViewSummary),
    ("chart_state", Permission::ChartView),
    ("chart_state_on_building_day", Permission::ChartView),
    ("chart_entries", Permission::ChartView),
    ("chart_procedure_codes", Permission::ChartView),
    ("chart_stops", Permission::ChartView),
    ("open_planned_items", Permission::ChartView),
    ("latest_plan_version_id", Permission::ChartView),
    ("chronological_events", Permission::ChartView),
    ("chart_history", Permission::ChartView),
    ("medical_history", Permission::ChartView),
    ("check_safety", Permission::ChartView),
    ("list_prescriptions", Permission::ChartView),
    ("chart_header", Permission::ChartView),
    ("list_outgoing_referrals", Permission::ChartView),
    ("list_incoming_referrals", Permission::PatientView),
    ("stored_lab_case", Permission::ChartView),
    ("replay_lab_case", Permission::ChartView),
    ("chart_summary", Permission::ChartView),
    ("chart_summary_deciding", Permission::ChartView),
    ("patient_estimate", Permission::ChartView),
    ("patient_estimate_for_provider", Permission::ChartView),
    ("bookable_plan_items", Permission::ScheduleBook),
    ("booking_history", Permission::ScheduleBook),
    ("stored_entry", Permission::ChartView),
    ("replay_entry", Permission::ChartView),
    ("stored_procedure", Permission::ChartView),
    ("replay_procedure", Permission::ChartView),
    ("stored_finding", Permission::ChartView),
    ("replay_finding", Permission::ChartView),
    ("list_clinical_findings", Permission::ChartView),
    ("current_perio_exam", Permission::ChartView),
    ("list_perio_exams", Permission::ChartView),
    ("print_perio_report", Permission::ChartView),
    ("replay_perio_exam", Permission::ChartView),
    ("perio_exam_versions", Permission::ChartView),
    ("staging_evidence", Permission::ChartView),
    ("compare_perio_exam", Permission::ChartView),
    ("export_perio_exam", Permission::ChartView),
    ("stored_plan", Permission::ChartView),
    ("replay_plan", Permission::ChartView),
    ("stored_document", Permission::ChartView),
    ("replay_document", Permission::ChartView),
    ("verify_document", Permission::ChartView),
    ("document_file", Permission::ChartView),
    ("chart_document_file", Permission::ChartView),
    ("chart_documents", Permission::ChartView),
    ("unregistered_files", Permission::ChartView),
    ("unregistered_files_up_to", Permission::ChartView),
    ("chart_notes", Permission::NoteView),
    ("stored_note", Permission::NoteView),
    ("replay_note", Permission::NoteView),
    ("current_text", Permission::NoteView),
    ("signed_text", Permission::NoteView),
    ("family_balances", Permission::MoneyViewLedger),
    ("unallocated_payments", Permission::MoneyViewLedger),
    ("patient_ledger", Permission::MoneyViewLedger),
    ("family_statement", Permission::MoneyViewLedger),
    ("patient_membership", Permission::MoneyViewLedger),
    ("patient_membership", Permission::PatientView),
    ("open_claims", Permission::ClaimView),
    ("stored_claim", Permission::ClaimView),
    ("scrub_claim", Permission::ClaimView),
    ("replay_claim", Permission::ClaimView),
    ("patient_claims", Permission::ClaimView),
    ("attachable_documents", Permission::ClaimPrepare),
    ("production", Permission::ReportProduction),
    ("collections", Permission::ReportFinancial),
    ("deposits", Permission::ReportFinancial),
    (
        "accounts_receivable_by_responsible",
        Permission::ReportFinancial,
    ),
    ("my_notifications", Permission::BreakglassReview),
    ("use_expires_at", Permission::BreakglassUse),
    ("pending_breakglass_reviews", Permission::BreakglassReview),
    ("overdue_breakglass_reviews", Permission::SecurityAuditView),
    ("security_admin_holders", Permission::SecurityAuditView),
    (
        "deactivated_security_admin_holders",
        Permission::SecurityAuditView,
    ),
    ("override_counts", Permission::SecurityAuditView),
    ("new_overrides", Permission::SecurityAuditView),
    ("modified_roles", Permission::SecurityAuditView),
    ("acknowledged_conflicts", Permission::SecurityAuditView),
    ("unused_permissions", Permission::SecurityAuditView),
    ("repeated_denials", Permission::SecurityAuditView),
    ("chart_opens_without_cause", Permission::SecurityAuditView),
    ("sole_admin_self_edits", Permission::SecurityAuditView),
    (
        "same_day_sole_admin_reversals",
        Permission::SecurityAuditView,
    ),
    ("flagged_breakglass_uses", Permission::SecurityAuditView),
    ("monthly_write_off_review", Permission::SecurityAuditView),
    ("pull_record_bundle", Permission::SecurityAuditView),
    ("pull_record_bundle", Permission::PatientView),
    ("pull_record_bundle", Permission::ClaimView),
    ("list_users", Permission::UsersManage),
    ("list_active_sessions", Permission::UsersManage),
    ("list_fee_schedules", Permission::SetupCatalog),
    ("list_provider_plan_networks", Permission::SetupCatalog),
    ("list_plan_office_fee_schedules", Permission::SetupCatalog),
    ("office_billing_config", Permission::SetupOffice),
    ("list_procedure_codes", Permission::SetupCatalog),
    ("practice_policies", Permission::SetupCatalog),
    ("list_online_booking_rules", Permission::SetupCatalog),
    ("list_api_clients", Permission::SecurityAdmin),
    ("list_integrations", Permission::SetupOffice),
    ("outbound_messaging_status", Permission::SetupOffice),
    ("support_diagnostics_snapshot", Permission::SetupOffice),
    ("office_clock_status", Permission::SecurityAdmin),
    ("list_office_heartbeats", Permission::SecurityAdmin),
    ("replay_offline_command_instants", Permission::SecurityAdmin),
];

pub const INTERNAL_READS: &[&str] = &[
    "blockers",
    "undo_block",
    "reader_can_undo_plan_entry",
    "refuse_undecidable_item",
    "command_added_plan_version",
    "charts_touched_by",
    "exam_chart",
    "entry_chart",
    "finding_chart",
    "procedure_chart",
    "note_chart",
    "lab_case_chart",
    "plan_item_chart",
    "warnings",
    "procedure_code_label",
    "collect_diagnostics",
    "reader_can_undo_creating_command",
    "chosen_fee_schedule",
    "read_stream",
    "rebuild_state",
    "entry_state",
    "replayed_state",
    "standing_money_on_procedure",
    "allocate_oldest_first",
    "replay",
    "events_of",
    "stored_state",
    "episodes",
    "window_open_at",
    "open_window_patients",
    "pending_review_counts",
    "stored_review_state",
    "review_events",
    "offered_undo",
    "sites_written_by",
    "exam_revision",
    "scrub",
    "read_for_audit",
    "read_saved_worklist_for_audit",
    "read_saved_worklist_csv_for_audit",
    "preview_worklist_batch_for_audit",
    "run_report",
    "export_report",
    "accounts_receivable_by_responsible_unaudited",
    "build_package",
    "prepare_document_file",
    "prepare_chart_document_file",
    "prepare_signed_form_file",
    "prepare_coverage_card_file",
    "prepare_unregistered_files",
    "prepare_unfiled_form_files",
    "prepare_unfiled_card_files",
    "prepare_v1_image_ingest",
    "open_plan",
    "check_message_allowed",
    "reconcile_bundle",
];

pub const NO_PATIENT_DATA_READS: &[&str] = &[
    "furcation_sites",
    "index",
    "parse",
    "to_csv",
    "share",
    "share_lines",
    "split",
    "cdt_coverage_category",
    "coverage_category_fallback",
    "insurance_plans",
    "lab_directory",
    "list_referral_sources",
    "list_referral_providers",
    "list_staff",
    "list_report_procedure_codes",
    "covers_segment",
    "covers_operatory_segment",
    "office_open_on",
    "event_hash",
    "check",
    "find_fee_cents",
    "new_ulid",
    "fill_random_bytes",
    "building_zone",
    "local_today",
    "local_now",
    "practice_today",
    "practice_date_at",
    "local_date_at",
    "today_in_zone",
    "resolve_range",
    "list_offices",
    "practice_summary",
    "list_office_operatories",
    "list_office_providers",
    "idle_lock_minutes",
    "command_menu_overlay",
    "perio_thresholds",
    "analytics_goals",
    "reliability_policy",
    "exception_thresholds",
    "worklist_batch_policy",
    "operatory_ids_named",
    "provider_ids_named",
    "provider_for_user",
    "appointment_type_ids_named",
    "appointment_type_practice_id",
    "office_permissions",
    "permits",
    "held_at_any_office",
    "can_open_breakglass",
    "chart_of_show_primary_command",
    "front_desk_adjustment_allowed",
    "revision_as_of",
    "retired_in",
    "replacement_code_ids",
    "preview_edition",
    "edition_in_force",
    "code_id",
    "sha256_hex",
    "sign_in",
    "user_id_for_login",
    "login_for_user_id",
    "owner_user_id",
    "role_diff",
    "people_search_limit",
    "transition",
    "allowed_actions",
    "counts",
    "transition_version",
    "allowed_version_actions",
    "waitlist_entry_transition",
    "waitlist_entry_allowed_actions",
    "waitlist_offer_transition",
    "waitlist_offer_allowed_actions",
    "deposit_transition",
    "deposit_allowed_actions",
    "web_intake_transition",
    "web_intake_allowed_actions",
    "flow_column",
    "parse_flow_column",
    "visit_days",
    "covers_day",
    "suggested_primary",
    "referral_guard",
    "invoice_guard",
    "link_visit_guard",
    "try_in_guard",
    "patient_contact_guard",
    "visit_lab_actions",
    "sql_names",
    "generate_secret",
    "otpauth_uri",
    "totp_code",
    "accept_code",
    "has_second_factor",
    "matching_allergy_alerts",
    "evaluate_pregnancy_risk",
    "effective_dea_schedule",
    "srp_quadrant_proposals",
    "is_srp_code",
    "is_adult_prophy_code",
    "is_perio_maintenance_code",
    "maintenance_payable_on",
    "evaluate_perio_maintenance",
    "format_interval_warning",
    "procedure_perio_warnings",
    "format_stage_grade",
    "dictionary_markdown",
    "parse_document_kind",
    "sync_record_transition",
    "sync_record_allowed_actions",
    "skew_refusal_sentence",
    "format_reconciliation_markdown",
    "write_reconciliation_reports",
    "hmac_sha256_hex",
    "step_transition",
    "step_allowed_actions",
    "approval_transition",
    "approval_allowed_actions",
    "alert_transition",
    "alert_allowed_actions",
    "validate_rule_spec",
    "evaluate_criteria",
    "render_template",
    "describe_planned_action",
    "is_global_automation_paused",
    "prepare_sign_in_check",
    "hash_password_text",
];

pub const AUTHENTICATION_OPERATIONS: &[&str] = &[
    "verify_sign_in",
    "commit_sign_in",
    "change_password",
    "commit_password_change",
    "enroll_second_factor",
    "verify_second_factor",
    "authenticate_api_client",
];

pub const SYSTEM_OPERATIONS: &[&str] = &[
    "run_outbox_once",
    "store_inbox",
    "seed_demo",
    "seed_demo_today",
    "append_event",
    "post_entry",
    "post_imported_entry",
    "install_bundle",
    "import_bundle",
    "import_bundle_with_progress",
    "install",
    "install_file",
    "open_session",
    "end_session_system",
    "close_orphaned_sessions",
    "record_api_client_log",
    "v1_read_production",
    "v1_read_appointments",
    "v1_list_integrations",
    "v1_book_appointment",
    "v1_take_payment",
    "v1_ingest_image",
    "commit_v1_image_ingest",
    "register_integration",
    "record_sync_failure",
    "record_sync_success",
    "stage_web_submission",
    "mcp_subscribe_events",
    "mcp_unsubscribe_events",
    "mcp_ack_events_cursor",
    "mcp_enqueue_webhook_deliveries",
    "mcp_record_webhook_attempt",
    "dispatch_domain_event_range",
    "evaluate_domain_event",
    "run_scheduled_workflow_rules",
    "resume_due_workflow_runs",
    "retry_failed_workflow_run",
];

pub struct RoleTemplate {
    pub key: &'static str,
    pub name: &'static str,
    pub assignable_by_manager: bool,
    pub adjustment_capped: bool,
    pub hidden: bool,
    pub permissions: &'static [Permission],
}

pub const ROLE_TEMPLATES: &[RoleTemplate] = &[
    RoleTemplate {
        key: "own",
        name: "Owner",
        assignable_by_manager: false,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::PatientMerge,
            Permission::ScheduleView,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::NoteView,
            Permission::MoneyViewLedger,
            Permission::MoneyClosePeriod,
            Permission::ClaimView,
            Permission::ReportProduction,
            Permission::ReportFinancial,
            Permission::SetupOffice,
            Permission::SetupCatalog,
            Permission::SetupFees,
            Permission::UsersManage,
            Permission::SecurityAdmin,
            Permission::SecurityAuditView,
            Permission::PhiViewIdentifiers,
            Permission::PhiExport,
            Permission::ImportRun,
            Permission::BreakglassReview,
        ],
    },
    RoleTemplate {
        key: "dds",
        name: "Dentist",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::ScheduleFlow,
            Permission::ScheduleHoursOwn,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::ChartRecord,
            Permission::ChartComplete,
            Permission::ChartCorrectOwn,
            Permission::ChartCorrectAny,
            Permission::PlanWrite,
            Permission::NoteView,
            Permission::NoteWrite,
            Permission::NoteSign,
            Permission::MoneyViewLedger,
            Permission::ClaimView,
            Permission::ReportOwnProduction,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "hyg",
        name: "Hygienist",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::ChartRecord,
            Permission::ChartComplete,
            Permission::ChartCorrectOwn,
            Permission::NoteView,
            Permission::NoteWrite,
            Permission::NoteSign,
            Permission::ReportOwnProduction,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "ef",
        name: "Expanded-function hygienist or EFDA",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::ScheduleView,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::ChartRecord,
            Permission::ChartComplete,
            Permission::ChartCorrectOwn,
            Permission::NoteView,
            Permission::NoteWrite,
            Permission::NoteSign,
            Permission::ReportOwnProduction,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "ast",
        name: "Dental assistant",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::ScheduleView,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::ChartRecord,
            Permission::ChartComplete,
            Permission::ChartCorrectOwn,
            Permission::NoteView,
            Permission::NoteWrite,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: FRONT_DESK_TEMPLATE,
        name: "Front desk",
        assignable_by_manager: true,
        adjustment_capped: true,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::MoneyViewLedger,
            Permission::MoneyCharge,
            Permission::MoneyReceive,
            Permission::MoneyAdjust,
            Permission::MoneyReverseOwn,
            Permission::ClaimView,
            Permission::PhiViewIdentifiers,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "bil",
        name: "Billing",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
            Permission::ChartViewSummary,
            Permission::MoneyViewLedger,
            Permission::MoneyCharge,
            Permission::MoneyReceive,
            Permission::MoneyAdjust,
            Permission::MoneyReverseOwn,
            Permission::ClaimView,
            Permission::ClaimPrepare,
            Permission::ClaimAdjudicate,
            Permission::ClaimPostPayment,
            Permission::ReportFinancial,
            Permission::PhiViewIdentifiers,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "tc",
        name: "Treatment coordinator",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: true,
        permissions: &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::ChartView,
            Permission::PlanWrite,
            Permission::MoneyViewLedger,
            Permission::ClaimView,
            Permission::BreakglassUse,
        ],
    },
    RoleTemplate {
        key: "om",
        name: "Office manager",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::PatientMerge,
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::ScheduleFlow,
            Permission::ChartViewSummary,
            Permission::MoneyViewLedger,
            Permission::MoneyCharge,
            Permission::MoneyDeposit,
            Permission::MoneyAdjust,
            Permission::MoneyReverseOwn,
            Permission::MoneyReverseAny,
            Permission::MoneyClosePeriod,
            Permission::MoneyRefund,
            Permission::ClaimView,
            Permission::ClaimAdjudicate,
            Permission::ReportProduction,
            Permission::ReportFinancial,
            Permission::SetupCatalog,
            Permission::UsersManage,
            Permission::SecurityAuditView,
            Permission::PhiViewIdentifiers,
            Permission::PhiExport,
            Permission::BreakglassUse,
            Permission::BreakglassReview,
        ],
    },
    RoleTemplate {
        key: "acc",
        name: "Outside accountant",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: true,
        permissions: &[
            Permission::PatientView,
            Permission::MoneyViewLedger,
            Permission::ReportProduction,
            Permission::ReportFinancial,
        ],
    },
    RoleTemplate {
        key: "it",
        name: "Technical support",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: true,
        permissions: &[Permission::SetupOffice],
    },
    RoleTemplate {
        key: AGENT_TEMPLATE,
        name: "Agent read-only",
        assignable_by_manager: true,
        adjustment_capped: false,
        hidden: false,
        permissions: &[Permission::PatientView, Permission::ScheduleView],
    },
];

pub(crate) fn seed_role_templates(db: &Db) -> rusqlite::Result<()> {
    db.in_transaction(|db| {
        for template in ROLE_TEMPLATES {
            let role_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO role (id, name, template_key, template_ver, assignable_by_manager, hidden) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    role_id,
                    template.name,
                    template.key,
                    TEMPLATE_VERSION,
                    template.assignable_by_manager,
                    template.hidden,
                ],
            )?;
            for permission in template.permissions {
                db.conn().execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                    params![role_id, permission.as_str()],
                )?;
            }
        }
        Ok(())
    })
}

#[derive(Default)]
struct Holdings {
    granted: BTreeSet<Permission>,
    denied: BTreeSet<Permission>,
}

impl Holdings {
    fn holds(&self, permission: Permission) -> bool {
        self.granted.contains(&permission) && !self.denied.contains(&permission)
    }

    fn satisfies(&self, required: Permission) -> bool {
        !self.denied.contains(&required)
            && (self.holds(required)
                || required
                    .implied_by()
                    .is_some_and(|implier| self.holds(implier)))
    }
}

pub(crate) fn satisfied_by(required: Permission, held: &[Permission]) -> bool {
    held.contains(&required)
        || required
            .implied_by()
            .is_some_and(|implier| held.contains(&implier))
}

pub fn permits(db: &Db, user_id: &str, access: &Access) -> rusqlite::Result<bool> {
    Ok(!users::is_deactivated(db, user_id)? && would_permit(db, user_id, access)?)
}

pub(crate) fn permits_practice_wide(
    db: &Db,
    user_id: &str,
    permission: Permission,
) -> rusqlite::Result<bool> {
    if users::is_deactivated(db, user_id)? {
        return Ok(false);
    }
    let holdings = holdings(db, user_id, |_, office_id| office_id.is_none())?;
    Ok(holdings.satisfies(permission))
}

pub(crate) fn would_permit(db: &Db, user_id: &str, access: &Access) -> rusqlite::Result<bool> {
    let holdings = holdings(db, user_id, |permission, office_id| {
        assignment_covers(permission, office_id, access.office_id)
    })?;
    Ok(holdings.satisfies(access.permission))
}

pub fn held_at_any_office(db: &Db, user_id: &str) -> rusqlite::Result<BTreeSet<Permission>> {
    if users::is_deactivated(db, user_id)? {
        return Ok(BTreeSet::new());
    }
    would_hold_at_any_office(db, user_id)
}

pub(crate) fn would_hold_at_any_office(
    db: &Db,
    user_id: &str,
) -> rusqlite::Result<BTreeSet<Permission>> {
    let holdings = holdings(db, user_id, |permission, office_id| {
        assignment_covers(permission, office_id, None)
    })?;
    Ok(holdings
        .granted
        .difference(&holdings.denied)
        .copied()
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficePermissions {
    pub held: BTreeSet<Permission>,
    pub holders: BTreeMap<String, Vec<String>>,
}

pub fn office_permissions(
    db: &Db,
    user_id: &str,
    office_id: &str,
) -> rusqlite::Result<Option<OfficePermissions>> {
    if !office_is_known(db, office_id)? {
        return Ok(None);
    }
    Ok(Some(OfficePermissions {
        held: effective_permissions(db, user_id, office_id)?,
        holders: permission_holders(db)?,
    }))
}

fn office_is_known(db: &Db, office_id: &str) -> rusqlite::Result<bool> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT 1 FROM office WHERE id = ?1")?;
    Ok(statement
        .query_row([office_id], |_| Ok(1))
        .optional()?
        .is_some())
}

fn effective_permissions(
    db: &Db,
    user_id: &str,
    office_id: &str,
) -> rusqlite::Result<BTreeSet<Permission>> {
    let holdings = holdings(db, user_id, |permission, assigned_office| {
        assignment_covers(permission, assigned_office, Some(office_id))
    })?;
    Ok(Permission::ALL
        .into_iter()
        .filter(|&permission| holdings.satisfies(permission))
        .collect())
}

fn permission_holders(db: &Db) -> rusqlite::Result<BTreeMap<String, Vec<String>>> {
    let mut holders: BTreeMap<String, BTreeSet<String>> = Permission::ALL
        .into_iter()
        .map(|permission| (permission.as_str().to_string(), BTreeSet::new()))
        .collect();
    let mut statement = db.conn().prepare_cached(
        "SELECT role_permission.permission, role.name \
         FROM role \
         JOIN role_permission ON role_permission.role_id = role.id \
         WHERE role.hidden = 0",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, Permission>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (permission, name) = row?;
        if let Some(names) = holders.get_mut(permission.as_str()) {
            names.insert(name);
        }
    }
    Ok(holders
        .into_iter()
        .map(|(permission, names)| (permission, names.into_iter().collect()))
        .collect())
}

fn holdings(
    db: &Db,
    user_id: &str,
    covers: impl Fn(Permission, Option<&str>) -> bool,
) -> rusqlite::Result<Holdings> {
    let mut holdings = Holdings::default();
    for (permission, office_id) in assigned_permissions(db, user_id)? {
        if covers(permission, office_id.as_deref()) {
            holdings.granted.insert(permission);
        }
    }
    for (permission, effect) in unexpired_overrides(db, user_id)? {
        match effect {
            OverrideEffect::Grant => holdings.granted.insert(permission),
            OverrideEffect::Deny => holdings.denied.insert(permission),
        };
    }
    Ok(holdings)
}

pub(crate) fn missing_on_original(
    db: &Db,
    user_id: &str,
    access: &Access,
    original: Original,
) -> Result<Option<Permission>, ZoneError> {
    if !permits(db, user_id, access)? {
        return Ok(Some(access.permission));
    }
    let Some(any_author) = access.permission.any_author() else {
        return Ok(None);
    };
    let broader = Access {
        permission: any_author,
        office_id: access.office_id,
    };
    if permits(db, user_id, &broader)? {
        return Ok(None);
    }
    if authored_on_this_building_day(db, user_id, original)? {
        Ok(None)
    } else {
        Ok(Some(any_author))
    }
}

pub(crate) fn authored_on_this_building_day(
    db: &Db,
    user_id: &str,
    original: Original,
) -> Result<bool, ZoneError> {
    for authorship in authorships(db, original)? {
        let within_window = match authorship {
            None => false,
            Some(authorship) => authorship.is_same_day_entry_by(db, user_id)?,
        };
        if !within_window {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Authorship {
    user_id: String,
    recorded_at: NaiveDateTime,
    office_ids: Vec<String>,
}

impl Authorship {
    fn is_same_day_entry_by(&self, db: &Db, user_id: &str) -> Result<bool, ZoneError> {
        if self.user_id != user_id {
            return Ok(false);
        }
        for office_id in &self.office_ids {
            let zone = local_time::building_zone(db, office_id)?;
            let entered_on = local_time::date_in_zone(zone, self.recorded_at);
            if entered_on != local_time::today_for_zone(db, zone) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn authorships(db: &Db, original: Original) -> rusqlite::Result<Vec<Option<Authorship>>> {
    let chart_authorships = match original {
        Original::ChartStream {
            stream_type,
            stream_id,
        } => vec![chart_events::authorship_of_stream(
            db,
            stream_type,
            stream_id,
        )?],
        Original::ChartCommand(command_id) => {
            vec![chart_events::authorship_of_command(db, command_id)?]
        }
        Original::PerioSites {
            exam_id,
            places,
            teeth,
        } => chart_events::perio::authorship_of_sites(db, exam_id, places, teeth)?,
        Original::JournalEntry(entry_id) => return Ok(vec![journal_authorship(db, entry_id)?]),
    };
    Ok(chart_authorships
        .into_iter()
        .map(|authorship| {
            authorship.map(|event| Authorship {
                user_id: event.user_id,
                recorded_at: event.recorded_at,
                office_ids: vec![event.office_id],
            })
        })
        .collect())
}

fn journal_authorship(db: &Db, entry_id: &str) -> rusqlite::Result<Option<Authorship>> {
    let mut entry_stmt = db
        .conn()
        .prepare_cached("SELECT entered_by, entered_at FROM journal_entry WHERE id = ?1")?;
    let entry: Option<(String, SqlInstant)> = entry_stmt
        .query_row([entry_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((user_id, entered_at)) = entry else {
        return Ok(None);
    };
    let mut statement = db.conn().prepare_cached(
        "SELECT DISTINCT office_id FROM journal_line WHERE entry_id = ?1 ORDER BY office_id",
    )?;
    let office_ids = statement
        .query_map([entry_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(Some(Authorship {
        user_id,
        recorded_at: entered_at.0,
        office_ids,
    }))
}

pub(crate) fn offices_permitting(
    db: &Db,
    user_id: &str,
    permission: Permission,
) -> rusqlite::Result<BTreeSet<String>> {
    if users::is_deactivated(db, user_id)? {
        return Ok(BTreeSet::new());
    }
    let mut statement = db
        .conn()
        .prepare_cached("SELECT id FROM office ORDER BY id")?;
    let offices = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let assigned = assigned_permissions(db, user_id)?;
    let overrides = unexpired_overrides(db, user_id)?;
    let mut override_granted = BTreeSet::new();
    let mut denied = BTreeSet::new();
    for (override_perm, effect) in overrides {
        match effect {
            OverrideEffect::Grant => override_granted.extend([override_perm]),
            OverrideEffect::Deny => denied.extend([override_perm]),
        }
    }
    Ok(offices
        .into_iter()
        .filter(|office_id| {
            let mut granted = override_granted.clone();
            granted.extend(
                assigned
                    .iter()
                    .filter(|(perm, assigned_office)| {
                        assignment_covers(*perm, assigned_office.as_deref(), Some(office_id))
                    })
                    .map(|(perm, _)| *perm),
            );
            Holdings {
                granted,
                denied: denied.clone(),
            }
            .satisfies(permission)
        })
        .collect())
}

pub(crate) fn patient_visible_in_offices(
    db: &Db,
    patient_id: &str,
    held_offices: &BTreeSet<String>,
) -> rusqlite::Result<bool> {
    if held_offices.is_empty() {
        return Ok(false);
    }
    let home: Option<String> = db
        .conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(home_office_id) = home else {
        return Ok(false);
    };
    if held_offices.contains(&home_office_id) {
        return Ok(true);
    }
    let mut appt_stmt = db.conn().prepare(
        "SELECT DISTINCT a.office_id \
         FROM appointment a \
         JOIN chart c ON c.id = a.chart_id \
         WHERE c.patient_id = ?1",
    )?;
    for office in appt_stmt.query_map([patient_id], |row| row.get::<_, String>(0))? {
        if held_offices.contains(&office?) {
            return Ok(true);
        }
    }
    let mut proc_stmt = db.conn().prepare(
        "SELECT DISTINCT p.office_id \
         FROM procedure p \
         JOIN chart c ON c.id = p.chart_id \
         WHERE c.patient_id = ?1",
    )?;
    for office in proc_stmt.query_map([patient_id], |row| row.get::<_, String>(0))? {
        if held_offices.contains(&office?) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn assignment_covers(
    permission: Permission,
    assigned_office: Option<&str>,
    acting_office: Option<&str>,
) -> bool {
    match (assigned_office, acting_office) {
        (None, _) => true,
        (Some(_), _) if permission.is_practice_wide() => false,
        (Some(_), None) => true,
        (Some(assigned), Some(acting)) => assigned == acting,
    }
}

struct AssignmentGrant {
    permission: Permission,
    office_id: Option<String>,
    role_id: String,
    role_name: String,
}

fn assignment_grants(db: &Db, user_id: &str) -> rusqlite::Result<Vec<AssignmentGrant>> {
    let today = SqlDate(local_time::the_practice_today(db)?);
    let mut statement = db.conn().prepare_cached(
        "SELECT role_permission.permission, user_role.office_id, role.id, role.name \
         FROM user_role \
         JOIN role ON role.id = user_role.role_id \
         JOIN role_permission ON role_permission.role_id = user_role.role_id \
         WHERE user_role.user_id = ?1 \
           AND user_role.effective_from <= ?2 \
           AND (user_role.effective_to IS NULL OR ?2 < user_role.effective_to) \
         ORDER BY role.name, role.id",
    )?;
    statement
        .query_map(params![user_id, today], |row| {
            Ok(AssignmentGrant {
                permission: row.get(0)?,
                office_id: row.get(1)?,
                role_id: row.get(2)?,
                role_name: row.get(3)?,
            })
        })?
        .collect()
}

fn assigned_permissions(
    db: &Db,
    user_id: &str,
) -> rusqlite::Result<Vec<(Permission, Option<String>)>> {
    Ok(assignment_grants(db, user_id)?
        .into_iter()
        .map(|grant| (grant.permission, grant.office_id))
        .collect())
}

pub(crate) fn current_role_names_granting(
    db: &Db,
    user_id: &str,
    permission: Permission,
) -> rusqlite::Result<Vec<String>> {
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    for grant in assignment_grants(db, user_id)? {
        if grant.permission == permission
            && assignment_covers(permission, grant.office_id.as_deref(), None)
            && seen.insert(grant.role_id)
        {
            names.push(grant.role_name);
        }
    }
    Ok(names)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideEffect {
    Grant,
    Deny,
}

impl OverrideEffect {
    pub fn as_str(self) -> &'static str {
        match self {
            OverrideEffect::Grant => "grant",
            OverrideEffect::Deny => "deny",
        }
    }
}

impl FromSql for OverrideEffect {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "grant" => Ok(OverrideEffect::Grant),
            "deny" => Ok(OverrideEffect::Deny),
            other => Err(FromSqlError::Other(
                format!("override effect outside the closed list: {other}").into(),
            )),
        }
    }
}

fn unexpired_overrides(
    db: &Db,
    user_id: &str,
) -> rusqlite::Result<Vec<(Permission, OverrideEffect)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT permission, effect FROM user_override \
         WHERE user_id = ?1 AND (expires_at IS NULL OR ?2 < expires_at)",
    )?;
    statement
        .query_map(params![user_id, SqlInstant(db.now_utc())], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

fn role_template_is_adjustment_capped(template_key: Option<&str>) -> bool {
    template_key.is_some_and(|key| {
        ROLE_TEMPLATES
            .iter()
            .any(|template| template.key == key && template.adjustment_capped)
    })
}

pub(crate) fn money_adjust_is_front_desk_capped(
    db: &Db,
    user_id: &str,
    office_id: &str,
) -> rusqlite::Result<bool> {
    if unexpired_overrides(db, user_id)?
        .into_iter()
        .any(|(permission, effect)| {
            permission == Permission::MoneyAdjust && effect == OverrideEffect::Grant
        })
    {
        return Ok(false);
    }
    let today = SqlDate(local_time::the_practice_today(db)?);
    let mut statement = db.conn().prepare(
        "SELECT user_role.office_id, role.template_key \
         FROM user_role \
         JOIN role ON role.id = user_role.role_id \
         JOIN role_permission ON role_permission.role_id = user_role.role_id \
         WHERE user_role.user_id = ?1 \
           AND role_permission.permission = ?2 \
           AND user_role.effective_from <= ?3 \
           AND (user_role.effective_to IS NULL OR ?3 < user_role.effective_to)",
    )?;
    let grants = statement
        .query_map(
            params![user_id, Permission::MoneyAdjust.as_str(), today],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut has_capped = false;
    for (assigned_office, template_key) in grants {
        if !assignment_covers(
            Permission::MoneyAdjust,
            assigned_office.as_deref(),
            Some(office_id),
        ) {
            continue;
        }
        if role_template_is_adjustment_capped(template_key.as_deref()) {
            has_capped = true;
        } else {
            return Ok(false);
        }
    }
    Ok(has_capped)
}

pub fn front_desk_adjustment_allowed(amount_cents: i64, cap_cents: i64) -> bool {
    cap_cents > 0
        && amount_cents
            .checked_abs()
            .is_some_and(|magnitude| magnitude <= cap_cents)
}
