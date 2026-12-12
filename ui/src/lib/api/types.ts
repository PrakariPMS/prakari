export type SignInRequest = { user_id: string, };

export type CredentialsRequest = { login: string, password: string, };

export type SessionRequest = CredentialsRequest | SignInRequest;

export type UnlockRequest = { password: string, };

export type SetIdleLockRequest = { idempotency_key: string, minutes: number, };

export type IdleLockPayload = { idle_lock_minutes: number, };

export type PasswordResetRequest = { login: string, password: string, };

export type PasswordChangeRequest = { old_password: string, new_password: string, };

export type ModeKind = "demo" | "database";

export type DemoUserPayload = { user_id: string, user_name: string, role_name: string, purpose: string, };

export type ModePayload = { mode: ModeKind, demo_users: Array<DemoUserPayload>, };

export type SessionPayload = { user_id: string, user_name: string, provider_id: string | null, provider_name: string | null, server_now: string, held_anywhere: Array<string>, idle_lock_minutes: number, };

export type SessionActionPayload = "end";

export type ActiveSessionPayload = { id: string, user_id: string, user_name: string, started_at: string, address: string, device: string, outside_office: boolean, second_factor: boolean, is_current: boolean, allowed_actions: Array<SessionActionPayload>, };

export type EndSessionRequest = { idempotency_key: string, };

export type SessionEndedPayload = { id: string, };

export type SecondFactorChallengePayload = { challenge_id: string, };

export type SecondFactorVerifyRequest = { challenge_id: string, code: string, };

export type SecondFactorSetupPayload = { secret: string, otpauth_uri: string, };

export type EnrollSecondFactorRequest = { idempotency_key: string, code: string, };

export type SecondFactorEnrolledPayload = { user_id: string, };

export type FlowEventPayload = { event_id: string, };

export type UndoAppointmentEventRequest = { event_id: string, };

export type CancelReasonPayload = "schedule_conflict" | "illness" | "cost" | "office_cancelled" | "other";

export type ChangeInitiatorPayload = "patient" | "office";

export type ReliabilityExcuseRequest = { idempotency_key: string, excused: boolean, reason: string, };

export type ReliabilityExcusePayload = { excuse_id: string, excused: boolean, };

export type ReliabilityIncidentKindPayload = "no_show" | "late_cancel" | "on_time_cancel" | "office_cancelled";

export type ReliabilityIncidentPayload = { event_id: string, appointment_id: string, office_id: string, local_date: string, kind: ReliabilityIncidentKindPayload, reason: string | null, initiator: string | null, excused: boolean, excuse_reason: string | null, rebooked: boolean, };

export type ReliabilitySummaryPayload = { effective_misses: number, window_months: number, no_show_count: number, late_cancel_count: number, consecutive_kept_visits: number, };

export type ReliabilityWarningPayload = { effective_misses: number, window_months: number, no_show_count: number, late_cancel_count: number, message: string, };

export type PrimeTimeWindowPayload = { weekday: number, start_time: string, end_time: string, };

export type ReliabilityPolicyPayload = { window_months: number, no_show_weight: number, late_cancel_weight: number, recovery_kept_visits: number, warn_threshold: number, restrict_threshold: number, prime_release_hours: number | null, prime_time_windows: Array<PrimeTimeWindowPayload>, deposit_cents: number, deposit_threshold: number, exempt_medicaid_from_deposit: boolean, deposit_exempt_plan_ids: Array<string>, deposit_self_pay_only: boolean, enforcement_enabled: boolean, };

export type SetReliabilityPolicyRequest = { idempotency_key?: string, window_months: number, no_show_weight: number, late_cancel_weight: number, recovery_kept_visits: number, warn_threshold: number, restrict_threshold: number, prime_release_hours?: number | null, prime_time_windows: Array<PrimeTimeWindowPayload>, deposit_cents: number, deposit_threshold: number, exempt_medicaid_from_deposit: boolean, deposit_exempt_plan_ids: Array<string>, deposit_self_pay_only: boolean, enforcement_enabled: boolean, };

export type ReliabilityOverrideKindPayload = "accommodation" | "clinical_urgency" | "staff_exception";

export type ReliabilityOverrideRequest = { kind: ReliabilityOverrideKindPayload, reason: string, };

export type ReliabilityRestrictedPayload = { error: string, message: string, effective_misses: number, restrict_threshold: number, window_months: number, release_hours: number | null, overridable: boolean, };

export type PatientReliabilityPayload = { patient_id: string, window_months: number, late_cancel_hours: number, no_show_count: number, late_cancel_count: number, on_time_cancel_count: number, office_cancel_count: number, excused_count: number, family_collapsed_count: number, counted_incidents: number, household_raw_miss_events: number, household_counted_incidents: number, consecutive_kept_visits: number, effective_misses: number, household_effective_misses: number, imported_excluded_count: number, incidents: Array<ReliabilityIncidentPayload>, };

export type CancelAppointmentRequest = { reason?: CancelReasonPayload | null, };

export type ShortNoticeItemPayload = { plan_item_id: string | null, procedure_id: string | null, };

export type ShortNoticePayload = { appointment_id: string, chart_id: string, office_id: string, starts_local: string, items: Array<ShortNoticeItemPayload>, };

export type CancelledVisitPayload = { appointment_id: string, chart_id: string, patient_id: string, patient_name: string, office_id: string, starts_local: string, ends_local: string, status: string, cancel_reason: string | null, appointment_type_id: string | null, allowed_actions: Array<VisitActionPayload>, };

export type RebookAppointmentRequest = { idempotency_key: string, starts_local: string, minutes: number, operatory_id: string, provider_id: string, exam_dentist_id: string | null, double_booking_override?: string | null, reliability_override?: ReliabilityOverrideRequest | null, };

export type ErrorPayload = { error: string, message: string | null, };

export type OfficePayload = { id: string, name: string, timezone: string, };

export type PermissionsPayload = { held: Array<string>, holders: { [key in string]: Array<string> }, break_glass_grants: Array<string>, break_glass_reasons: Array<string>, break_glass_patients: Array<string>, can_break_glass: boolean, pending_break_glass_reviews: number, overdue_break_glass_reviews: number, };

export type OpenBreakglassRequest = { idempotency_key: string, reason_code: string, reason_text: string | null, };

export type BreakglassWindowPayload = { id: string, patient_id: string, expires_at: string, };

export type ReviewBreakglassRequest = { idempotency_key: string, outcome: string, note: string | null, };

export type UndoBreakglassReviewRequest = { idempotency_key: string, };

export type UserChangeRequest = { idempotency_key: string, };

export type UserStatePayload = "active" | "deactivated";

export type UserActionPayload = "deactivate" | "undo" | "reactivate" | "clear_second_factor";

export type UserPayload = { id: string, name: string, login: string | null, state: UserStatePayload, allowed_actions: Array<UserActionPayload>, };

export type BreakglassReviewedPayload = { id: string, };

export type BreakglassReviewActionPayload = "review" | "flag" | "undo";

export type BreakglassReviewPayload = { id: string, user_id: string, user_name: string, patient_id: string, patient_name: string, reason_code: string, note: string, started_at: string, overdue: boolean, allowed_actions: Array<BreakglassReviewActionPayload>, };

export type NextVisitPayload = { appointment_id: string, office_id: string, date: string, starts_local: string, };

export type RecallKindPayload = "prophy" | "perio_maintenance";

export type DueRecallPayload = { chart_id: string, patient_id: string, patient_name: string, last_trigger_date: string, due_date: string, months_overdue: number, interval_months: number, recall_kind: RecallKindPayload, counted_from: string, next_visit: NextVisitPayload | null, next_visit_withheld: boolean, bookable: boolean, last_contact: LastContactPayload | null, };

export type LastContactPayload = { contacted_on: string, outcome: ContactOutcomePayload, };

export type ContactOutcomePayload = "will_call" | "left_message" | "no_answer" | "declined" | "booked";

export type ContactPurposePayload = "recall" | "treatment" | "reactivation";

export type OutreachReasonPayload = "moved" | "deceased" | "do_not_contact" | "declined_recall";

export type OutreachStopPayload = { reason: OutreachReasonPayload, stopped_on: string, };

export type SetOutreachStopRequest = { idempotency_key: string, reason: OutreachReasonPayload | null, };

export type OutreachStopSetPayload = { patient_id: string, };

export type RecordRecallContactRequest = { idempotency_key: string, outcome: ContactOutcomePayload, purpose?: ContactPurposePayload, };

export type RecallContactRecordedPayload = { contact_id: string, };

export type PeopleMatchPayload = { person_id: string, patient_id: string, chart_id: string | null, display_name: string, chart_number: string | null, birth_date: string | null, next_visit: NextVisitPayload | null, next_visit_withheld: boolean, };

export type PatientPayload = { patient_id: string, display_name: string, birth_date: string | null, chart_number: string | null, home_office_id: string, chart_id: string | null, merged_into_patient_id: string | null, merged_into_display_name: string | null, };

export type PreviewPatientMergeRequest = { source_patient_id: string, target_patient_id: string, };

export type MergePatientsRequest = { idempotency_key: string, source_patient_id: string, target_patient_id: string, reason: string, };

export type PatientMergeRedirectPayload = { patient_id: string, display_name: string, merged_at: string, reason: string, };

export type PatientMergeSidePayload = { patient_id: string, person_id: string, display_name: string, birth_date: string | null, mobile_phone: string | null, email: string | null, chart_number: string | null, home_office_id: string, record_state: string, merged_into_patient_id: string | null, balance_cents: number, credit_cents: number, active_coverages: Array<string>, future_appointments_count: number, charts_count: number, documents_count: number, open_claims_count: number, open_lab_cases_count: number, };

export type PatientMergeConflictPayload = { code: string, message: string, };

export type PatientMergePreviewPayload = { source: PatientMergeSidePayload, target: PatientMergeSidePayload, can_merge: boolean, blocking_conflicts: Array<PatientMergeConflictPayload>, };

export type PatientMergeResultPayload = { merge_id: string, source_patient_id: string, target_patient_id: string, target_display_name: string, reason: string, merged_at: string, rehomed_appointments: number, rehomed_waitlist_entries: number, rehomed_patient_recalls: number, rehomed_responsible_links: number, rehomed_external_identifiers: number, linked_charts: number, };

export type RegisterPersonPayload = { first_name: string, last_name: string, birth_date: string, mobile_phone?: string | null, email?: string | null, };

export type RegisterPatientRequest = { idempotency_key: string, home_office_id: string, person?: RegisterPersonPayload | null, person_id?: string | null, responsible_person_id?: string | null, duplicate_override?: string | null, referral_source_id?: string | null, referral_note?: string | null, referring_provider_id?: string | null, incoming_referral_reason?: string | null, };

export type RegisteredPatientPayload = { patient_id: string, person_id: string, chart_id: string, };

export type CreatePersonRequest = { idempotency_key: string, first_name: string, last_name: string, birth_date?: string | null, mobile_phone?: string | null, email?: string | null, };

export type CreatedPersonPayload = { person_id: string, };

export type SubscriberRelationshipPayload = "self" | "spouse" | "child" | "other";

export type CoverageOrdinalPayload = "primary" | "secondary";

export type CoverageOrderReasonPayload = "medicaid_last" | "own_plan_first" | "birthday_rule" | "longer_coverage";

export type CoverageOrderSuggestionPayload = { suggested_ordinal: CoverageOrdinalPayload | null, reason: CoverageOrderReasonPayload | null, swap_existing_primary_plan_name: string | null, };

export type AddCoverageRequest = { idempotency_key: string, insurance_plan_id: string, subscriber_person_id: string, subscriber_relationship: SubscriberRelationshipPayload, member_id?: string | null, group_number?: string | null, ordinal: CoverageOrdinalPayload, effective_from: string, demote_existing_primary: boolean, };

export type CoverageAddedPayload = { coverage_id: string, };

export type CoverageCardSidePayload = "front" | "back" | "both";

export type ScanInsuranceCardRequest = { idempotency_key: string, relative_path: string, side: CoverageCardSidePayload, insurance_plan_id: string, subscriber_person_id: string, subscriber_relationship: SubscriberRelationshipPayload, member_id?: string | null, group_number?: string | null, ordinal: CoverageOrdinalPayload, effective_from: string, demote_existing_primary: boolean, };

export type ScannedCoverageCardPayload = { coverage_id: string, coverage_document_id: string, document_id: string, };

export type CoverageDocumentPayload = { coverage_document_id: string, document_id: string, side: CoverageCardSidePayload, file_name: string, media_type: string, scanned_at: string, };

export type UpcomingCoveragePayload = { plan_name: string, effective_from: string, };

export type SexPayload = "female" | "male" | "other";

export type SetPersonDetailsRequest = { idempotency_key: string, preferred_name?: string | null, sex?: SexPayload | null, language?: string | null, interpreter_needed: boolean, };

export type PersonDetailsSetPayload = { person_id: string, };

export type SetProviderOfRecordRequest = { idempotency_key: string, provider_id?: string | null, };

export type ProviderOfRecordSetPayload = { patient_id: string, };

export type SetTreatmentFollowUpOwnerRequest = { idempotency_key: string, user_id?: string | null, };

export type TreatmentFollowUpOwnerSetPayload = { patient_id: string, };

export type StaffPayload = { id: string, name: string, };

export type SetRecallPlanRequest = { idempotency_key: string, interval_months?: number | null, kind: RecallKindPayload, restart: boolean, };

export type RecallPlanSetPayload = { patient_id: string, };

export type ProviderOfRecordPayload = { id: string, name: string, };

export type OfficeProviderPayload = { id: string, name: string, provider_role: string | null, };

export type DuplicateCandidatePayload = { person_id: string, patient_id: string | null, display_name: string, birth_date: string | null, mobile_phone: string | null, chart_number: string | null, };

export type DuplicatePatientPayload = { error: string, message: string, candidates: Array<DuplicateCandidatePayload>, };

export type PersonHitPayload = { person_id: string, display_name: string, birth_date: string | null, patient_id: string | null, };

export type PlanKindPayload = "ppo" | "dhmo";

export type InsurancePlanPayload = { insurance_plan_id: string, name: string, carrier_id: string, carrier_name: string, is_medicaid: boolean, plan_kind: PlanKindPayload, monthly_capitation_cents: number | null, };

export type CreateDhmoPlanRequest = { idempotency_key: string, carrier_name: string, name: string, monthly_capitation_cents: number, fee_schedule_id: string, };

export type LabPayload = { id: string, name: string, phone: string | null, turnaround_business_days: number, due_on: string, };

export type SetLabRequest = { idempotency_key: string, name: string, phone?: string | null, turnaround_business_days: number, };

export type LabSetPayload = { id: string, };

export type ResponsiblePartyPayload = { person_id: string, display_name: string, mobile_phone: string | null, is_self: boolean, is_guardian: boolean, };

export type VerificationOutcomePayload = "benefits_confirmed" | "benefits_not_confirmed" | "terminated";

export type VerificationSourcePayload = "phone" | "portal";

export type VerificationPayload = { verification_id: string, outcome: VerificationOutcomePayload, verified_on: string, terminated_on: string | null, source: VerificationSourcePayload, reference: string | null, annual_max_remaining_cents: number | null, deductible_remaining_cents: number | null, recorded_at: string, };

export type RecordVerificationRequest = { idempotency_key: string, outcome: VerificationOutcomePayload, verified_on: string, terminated_on?: string | null, source: VerificationSourcePayload, reference?: string | null, annual_max_remaining_cents?: number | null, deductible_remaining_cents?: number | null, };

export type VerificationRecordedPayload = { verification_id: string, };

export type CoveragePayload = { coverage_id: string, insurance_plan_id: string, plan_name: string, carrier_name: string, plan_kind: PlanKindPayload, monthly_capitation_cents: number | null, subscriber_person_id: string, subscriber_name: string, subscriber_relationship: SubscriberRelationshipPayload, member_id: string | null, group_number: string | null, ordinal: CoverageOrdinalPayload, effective_from: string, effective_to: string | null, verifications: Array<VerificationPayload>, card_documents: Array<CoverageDocumentPayload>, };

export type RecallPlanPayload = { interval_months: number | null, kind: RecallKindPayload, from: string | null, };

export type RegistrationPayload = { patient_id: string, person_id: string, display_name: string, birth_date: string | null, mobile_phone: string | null, email: string | null, chart_number: string | null, home_office_id: string, preferred_name: string | null, sex: string | null, language: string | null, interpreter_needed: boolean, provider_of_record: ProviderOfRecordPayload | null, responsible_party: ResponsiblePartyPayload | null, coverage: Array<CoveragePayload>, recall_plan: RecallPlanPayload, referral: PatientReferralPayload | null, incoming_referrals: Array<IncomingReferralPayload>, outreach_stop: OutreachStopPayload | null, communication_preference: CommunicationPreferencePayload | null, marketing_consent: MarketingConsentPayload | null, allowed_actions: Array<string>, merged_into: PatientMergeRedirectPayload | null, };

export type PatientReferralPayload = { source_id: string, source: string, note: string | null, };

export type ReferralSourcePayload = { id: string, name: string, retired: boolean, };

export type SetReferralSourceRequest = { idempotency_key: string, id?: string | null, name: string, retired: boolean, };

export type ReferralSourceSetPayload = { id: string, };

export type SetPatientReferralRequest = { idempotency_key: string, referral_source_id?: string | null, note?: string | null, };

export type PatientReferralSetPayload = { patient_id: string, };

export type ResourceKind = "provider" | "operatory";

export type ResourcePayload = { kind: ResourceKind, id: string, };

export type ReservationRolePayload = "operatory" | "dentist" | "hygienist" | "patient";

export type ReservationConflictPayload = { role: ReservationRolePayload, appointment_id: string | null, patient_name: string | null, starts_local: string | null, ends_local: string | null, office_id: string | null, };

export type SlotConflictPayload = { error: string, role?: ReservationRolePayload, override_allowed: boolean, message: string | null, conflicts: Array<ReservationConflictPayload>, other_office_id?: string, other_office_name?: string, travel_minutes?: number, travel_required?: boolean, };

export type ReplacementStillBookedPayload = { error: string, message: string | null, date: string, starts_local: string, ends_local: string, };

export type OpenHoursPayload = { opens_local: string, closes_local: string, };

export type OperatoryKindPayload = "chair" | "note_lane";

export type OperatoryColumnPayload = { id: string, name: string, kind: OperatoryKindPayload, available_minutes: number, open_minutes: number, };

export type AppointmentTypePayload = { id: string, name: string, color: string, is_emergency: boolean, };

export type ProviderSegmentPayload = { role: ReservationRolePayload, provider_id: string, provider_name: string, starts_local: string, ends_local: string, };

export type VisitFlowPayload = "arrived" | "seated" | "checked_out";

export type VisitActionPayload = "book" | "confirm" | "left_message" | "unconfirm" | "arrive" | "seat" | "check_out" | "no_show" | "cancel" | "reschedule" | "complete" | "rebook" | "undo_booking";

export type AppointmentUndoPayload = { event_id: string, };

export type BasisKindPayload = "estimate" | "dhmo" | "frequency_limit" | "from_eob" | "self_pay" | "unknown";

export type BasisPayload = { kind: BasisKindPayload, note: string, };

export type AppointmentItemPayload = { appointment_item_id: string, plan_item_id: string | null, procedure_id: string | null, code: string, label: string, target: string | null, fee_cents: number | null, patient_cents: number | null, estimate_basis: BasisPayload | null, };

export type AppointmentLabPayload = { lab_case_id: string, items_text: string, lab_name: string, lab_phone: string | null, stage: string, overdue: boolean, due_on: string | null, is_try_in: boolean, call_name: string | null, call_phone: string | null, allowed_actions: Array<VisitLabActionPayload>, };

export type AppointmentPayload = { appointment_id: string, chart_id: string, patient_id: string, patient_name: string, chart_number: string | null, birth_date: string | null, plan_name: string | null, upcoming_coverage: UpcomingCoveragePayload | null, out_of_network_plan: string | null, verify_coverage: boolean, missing_forms_count: number | null, balance_cents: number | null, lab: AppointmentLabPayload | null, alerts: Array<string>, appointment_type: AppointmentTypePayload | null, starts_local: string, ends_local: string, status: string, confirmation: string, asap: boolean, time_review: boolean, procedure_codes: Array<string>, items: Array<AppointmentItemPayload>, medical_alert: boolean, operatory_id: string | null, provider_segments: Array<ProviderSegmentPayload>, flow: VisitFlowPayload | null, arrived_at: string | null, allowed_actions: Array<VisitActionPayload>, undo: AppointmentUndoPayload | null, deposit: AppointmentDepositPayload | null, reliability: ReliabilitySummaryPayload | null, };

export type BlockoutPayload = { resource: ResourcePayload, resource_name: string, starts_local: string, ends_local: string, };

export type AvailabilityBandPayload = { resource: ResourcePayload, resource_name: string, starts_local: string, ends_local: string, };

export type ZoneBandPayload = { resource: ResourcePayload, resource_name: string, appointment_type_id: string, appointment_type_name: string, starts_local: string, ends_local: string, };

export type UtilizationPayload = { available_minutes: number, booked_minutes: number, open_minutes: number, ratio: number, };

export type ProductionPayload = { scheduled_cents: number, goal_cents: number, };

export type DayBookPayload = { office_id: string, office_name: string, timezone: string, date: string, open_hours: OpenHoursPayload | null, operatories: Array<OperatoryColumnPayload>, appointments: Array<AppointmentPayload>, blockouts: Array<BlockoutPayload>, availability: Array<AvailabilityBandPayload>, zones: Array<ZoneBandPayload>, utilization: UtilizationPayload, production: ProductionPayload | null, cancelled_production_cents: number, };

export type GapCandidateSourcePayload = "asap" | "unscheduled";

export type GapCandidatePayload = { patient_id: string, patient_name: string | null, appointment_id: string, source: GapCandidateSourcePayload, appointment_type_id: string, appointment_type_name: string, duration_minutes: number, matches_zone: boolean, can_fill: boolean, provider_id: string | null, exam_dentist_id: string | null, original_starts_local: string, };

export type MonthDayOpeningsPayload = { date: string, closed: boolean, open_slots: number, dots: number, };

export type MonthOpeningsPayload = { office_id: string, month: string, days: Array<MonthDayOpeningsPayload>, };

export type BookAppointmentRequest = { idempotency_key: string, patient_id: string, office_id: string, appointment_type_id: string, starts_local: string, minutes: number, operatory_id: string, provider_id: string, exam_dentist_id: string | null, double_booking_override?: string | null, plan_item_ids?: Array<string>, predetermination_override_reason?: string | null, reliability_override?: ReliabilityOverrideRequest | null, };

export type RescheduleAppointmentRequest = { idempotency_key: string, starts_local: string, minutes: number, operatory_id: string, provider_id: string, exam_dentist_id: string | null, double_booking_override?: string | null, reason?: CancelReasonPayload | null, initiator?: ChangeInitiatorPayload | null, reliability_override?: ReliabilityOverrideRequest | null, };

export type MoveCheckPayload = { free: boolean, };

export type BookedAppointmentPayload = { appointment_id: string, event_id: string, warnings: Array<ZoneWarningPayload>, reliability_warning?: ReliabilityWarningPayload, };

export type BookingAppointmentTypePayload = { id: string, name: string, color: string, provider_role: string | null, default_minutes: number | null, exam_minutes: number | null, is_emergency: boolean, operatory_ids: Array<string>, };

export type BookingOpeningsPayload = { slots: Array<BookingSlotPayload>, truncated: boolean, from?: string, through?: string, };

export type BookingProviderPayload = { id: string, name: string, out_of_network_plan: string | null, };

export type BookingProvidersPayload = { providers: Array<BookingProviderPayload>, dentists: Array<BookingProviderPayload>, default_provider_id: string | null, default_dentist_id: string | null, };

export type BookingSlotPayload = { starts_local: string, provider_id: string, operatory_id: string, exam_dentist_id: string | null, in_matching_zone: boolean, };

export type OpeningPayload = { resource: ResourcePayload, starts_local: string, ends_local: string, in_matching_zone: boolean, };

export type ZoneWarningPayload = { resource_kind: string, resource_id: string, };

export type FindingTypePayload = "existing_restoration" | "existing_sealant" | "existing_crown" | "existing_veneer" | "existing_root_canal" | "existing_post_core" | "existing_implant" | "existing_bridge_retainer" | "existing_pontic" | "existing_other" | "existing_denture_full" | "existing_denture_partial" | "caries" | "defective_restoration" | "fracture" | "impacted" | "unerupted" | "periapical_lesion" | "condition_other" | "missing" | "present";

export type EntryIdPayload = { "kind": "finding", id: string, } | { "kind": "procedure", id: string, } | { "kind": "plan_item", id: string, };

export type LegendPayload = "existing" | "completed" | "condition" | "planned";

export type LayerKindPayload = "restoration" | "sealant" | "crown" | "veneer" | "root_canal" | "post_core" | "bridge_retainer" | "pontic" | "implant" | "extraction" | "caries" | "defective_restoration" | "fracture" | "periapical_lesion" | "existing_other" | "condition_other" | "denture_full" | "denture_partial" | "region_work";

export type LayerSubjectPayload = { "kind": "procedure_code", code: string, description: string, } | { "kind": "finding_type", finding_type: FindingTypePayload, };

export type LayerPayload = { kind: LayerKindPayload, legend: LegendPayload, material: Material | null, alloy: AlloyGrade | null, label: string | null, source: EntryIdPayload, visit: number | null, subject: LayerSubjectPayload | null, referred: boolean, };

export type PresencePayload = { "kind": "erupted" } | { "kind": "unerupted", impacted: boolean, } | { "kind": "missing", reason: MissingReason | null, } | { "kind": "implant" } | { "kind": "pontic" };

export type SurfacesPayload = { mesial: Array<LayerPayload>, occlusal_incisal: Array<LayerPayload>, distal: Array<LayerPayload>, buccal_facial: Array<LayerPayload>, lingual: Array<LayerPayload>, };

export type ToothStatePayload = { tooth: string, parent: string | null, presence: PresencePayload, presence_set_by: EntryIdPayload | null, layers: Array<LayerPayload>, surfaces: SurfacesPayload, };

export type ChartTargetPayload = { numbering_system: string | null, tooth: string | null, surfaces: string | null, region_kind: string | null, region: string | null, last_event_id: string, };

export type UnplacedPayload = { source: EntryIdPayload, target: ChartTargetPayload, };

export type RegionStatePayload = { region_kind: string, region: string | null, layers: Array<LayerPayload>, };

export type HistoryDatePayload = { kind: string, service_date: string, code: string, description: string, };

export type ChartStatePayload = { as_of: string, teeth: Array<ToothStatePayload>, upper_arch: Array<LayerPayload>, lower_arch: Array<LayerPayload>, regions: Array<RegionStatePayload>, unplaced: Array<UnplacedPayload>, show_primary_teeth: boolean, birth_date: string | null, history_dates: Array<HistoryDatePayload>, };

export type ChartHeaderPayload = { patient_id: string, patient_name: string, birth_date: string | null, chart_number: string | null, medical_alerts: Array<string>, };

export type AllergyStatusPayload = "unknown_history" | "no_known_allergies" | "has_allergies";

export type HistoryEntryActionPayload = "revise" | "enter_in_error" | "inactivate";

export type SupersededVersionPayload = { name: string, detail: string | null, source: string | null, superseded_at: string, reason: string, };

export type HistoryEntryPayload = { id: string, name: string, detail: string | null, source: string | null, status: string, provenance: string, recorded_at: string, recorded_on: string, recorded_by: string, allowed_actions: Array<HistoryEntryActionPayload>, superseded: Array<SupersededVersionPayload>, };

export type LastReviewPayload = { user_name: string, recorded_at: string, lists: Array<string>, patient_confirmed: boolean, at_visit: boolean, };

export type MedicalHistoryAcknowledgmentPayload = { id: string, chart_id: string, patient_id: string, signer_name: string, signer_person_id: string | null, signed_on: string, acknowledged_at: string, recorded_by_user_id: string, recorded_by_name: string, at_visit: boolean, note: string | null, };

export type MedicalHistoryPayload = { allergy_status: AllergyStatusPayload, last_review: LastReviewPayload | null, allergies: Array<HistoryEntryPayload>, medications: Array<HistoryEntryPayload>, risk_flags: Array<HistoryEntryPayload>, vitals: Array<HistoryEntryPayload>, premed_taken_today: PremedTakenPayload | null, acknowledgments: Array<MedicalHistoryAcknowledgmentPayload>, };

export type BundleProcedurePayload = { id: string, code: string, description: string, service_date: string, tooth: string | null, surfaces: string | null, region_kind: string | null, region: string | null, provider_name: string, office_id: string, fee_cents: number | null, selected: boolean, };

export type BundleToothLayerPayload = { kind: string, legend: string, label: string | null, surfaces: Array<string>, };

export type BundleToothStatePayload = { tooth: string, presence: string, layers: Array<BundleToothLayerPayload>, };

export type BundleRegionStatePayload = { region_kind: string, region: string | null, layers: Array<BundleToothLayerPayload>, };

export type BundleChartStatePayload = { as_of: string, teeth: Array<BundleToothStatePayload>, regions: Array<BundleRegionStatePayload>, };

export type BundleRadiographPayload = { id: string, kind: string, media_type: string, relative_path: string, checksum: string, teeth: Array<string>, procedure_id: string | null, provider_name: string | null, acquired_on: string | null, registered_at: string, };

export type BundleConsentPayload = { id: string, form_type: string, status: string, document_id: string | null, signer_name: string | null, signer_person_id: string | null, refusal_reason: string | null, refusal_note: string | null, signed_on: string, filed_at: string, filed_by_name: string, filed_from: string, };

export type BundleClaimLinePayload = { line_number: number, procedure_id: string, code: string, service_date: string, tooth: string | null, surfaces: string | null, provider_name: string, fee_cents: number, allowed_cents: number, payer_allowed_cents: number | null, paid_cents: number, write_off_cents: number, patient_cents: number, open_cents: number, };

export type BundleClaimPayload = { claim_id: string, status: string, carrier: string, plan: string, submitted_at: string | null, fee_cents: number, allowed_cents: number, lines: Array<BundleClaimLinePayload>, };

export type BundleAuditEntryPayload = { key: string, occurred_at: string, occurred_at_local: string, user_id: string, user_name: string, kind: string, action: string, target_table: string, target_id: string, outcome: string, permission: string | null, reason: string | null, field: string | null, before: string | null, after: string | null, };

export type RecordBundlePayload = { patient_id: string, patient_name: string, chart_id: string, chart_number: string | null, procedure_id: string | null, as_of: string, reason: string, pulled_by_user_id: string, pulled_by_name: string, pulled_at: string, procedures: Array<BundleProcedurePayload>, chart_state: BundleChartStatePayload, notes: Array<ChartNotePayload>, radiographs: Array<BundleRadiographPayload>, consents: Array<BundleConsentPayload>, acknowledgments: Array<MedicalHistoryAcknowledgmentPayload>, claims: Array<BundleClaimPayload>, audit_trail: Array<BundleAuditEntryPayload>, };

export type PremedTakenPayload = { user_name: string, recorded_at: string, };

export type NoteActionPayload = "sign" | "correct";

export type NoteSignedPayload = { signer_name: string, signed_at: string, };

export type NoteRevisionPayload = { event_id: string, body: string, recorded_at: string, author_name: string, reason: string | null, corrects_signed_event_id: string | null, signed: NoteSignedPayload | null, };

export type ChartNotePayload = { id: string, body: string, revision_event_id: string, revision_hash: string, recorded_at: string, author_name: string, provider_name: string | null, appointment_id: string | null, teeth: Array<string>, procedure_ids: Array<string>, signed: NoteSignedPayload | null, allowed_actions: Array<NoteActionPayload>, revisions: Array<NoteRevisionPayload>, };

export type PlanVersionPayload = { version_id: string | null, };

export type PerioSiteReadingPayload = { tooth: number, site: PerioSite, depth_mm: number | null, under_threshold: boolean, bleeding: boolean, suppuration: boolean, recession_mm: number | null, cal_mm: number | null, cal_inconsistent: boolean, furcation: number | null, mgj_mm: number | null, mucogingival_defect: boolean, plaque: boolean, calculus: boolean, depth_provenance: ValueOriginPayload, recession_provenance: ValueOriginPayload, bleeding_provenance: ValueOriginPayload, author_event_id: string | null, undoable_by_reader: boolean, undo_command_id: string | null, undo_refusal: string | null, };

export type PerioSurfaceObservationPayload = { facial_max_recession_mm: number | null, lingual_max_recession_mm: number | null, scope: string, };

export type PerioToothReadingPayload = { tooth: number, mobility: number | null, surface_observations?: PerioSurfaceObservationPayload, };

export type PerioExamPayload = { id: string, chart_id: string, exam_on: string, recorded_at: string, status: string, finished_at: string | null, carried_from: CarriedFromPayload | null, sites_assessed: number, sites_eligible: number, bleeding_sites: number, bleeding_pct_tenths: number | null, plaque_sites: number, plaque_pct_tenths: number | null, calculus_sites: number, calculus_pct_tenths: number | null, coverage: PerioCoveragePayload, sites_carried: number, recorded_by: Array<string>, last_event_id: string, revision: number, stage: number | null, grade: string | null, bone_loss_pct: number | null, sites: Array<PerioSiteReadingPayload>, teeth: Array<PerioToothReadingPayload>, absent_teeth: Array<number>, allowed_actions: Array<PerioExamActionPayload>, enter_in_error_refusal: string | null, finish_refusal: string | null, srp_recommendations: Array<SrpQuadrantRecommendationPayload>, };

export type PerioExamActionPayload = "recorded" | "readings_added" | "revised" | "readings_undone" | "entered_in_error" | "recording_undone" | "staged" | "finished" | "carried_forward" | "bone_loss_recorded" | "surface_recession_recorded";

export type PerioSurface = "facial" | "lingual";

export type RecordPerioSurfaceRecessionRequest = { idempotency_key: string, exam_id: string | null, exam_on: string | null, tooth: number, surface: PerioSurface, max_recession_mm: number, };

export type RecordPerioSurfaceRecessionResponse = { exam_id: string, };

export type PerioExportDepthStatePayload = "measured" | "unavailable" | "under_threshold" | "carried";

export type PerioExportRecessionStatePayload = "measured" | "unavailable" | "carried";

export type PerioExportCalStatePayload = "measured" | "unavailable" | "inconsistent";

export type PerioExportSitePayload = { tooth: number, site: PerioSite, depth_mm: number | null, depth_state: PerioExportDepthStatePayload, recession_mm: number | null, recession_state: PerioExportRecessionStatePayload, cal_mm: number | null, cal_state: PerioExportCalStatePayload, bleeding: boolean, suppuration: boolean, mgj_mm: number | null, mucogingival_defect: boolean, plaque: boolean, calculus: boolean, };

export type PerioExportSurfaceObservationPayload = { tooth: number, facial_max_recession_mm: number | null, lingual_max_recession_mm: number | null, scope: string, };

export type PerioExamExportPayload = { exam_id: string, exam_on: string, patient_id: string, margin_convention: string, cal_formula: string, sites: Array<PerioExportSitePayload>, surface_observations: Array<PerioExportSurfaceObservationPayload>, };

export type WorstAttachmentPayload = { cal_mm: number, tooth: number, site: PerioSite, };

export type LostToothPayload = { tooth: number, reason: MissingReason | null, finding_id: string | null, procedure_id: string | null, };

export type ToothLossPayload = { periodontal: Array<LostToothPayload>, cause_not_recorded: Array<LostToothPayload>, not_counted: Array<LostToothPayload>, };

export type StagingEvidencePayload = { exam_id: string, exam_on: string, worst_attachment: WorstAttachmentPayload | null, bone_loss_pct: number | null, tooth_loss: ToothLossPayload, tobacco: string | null, diabetes: string | null, stage: number | null, grade: string | null, };

export type ValueOriginPayload = "measured" | "carried";

export type CarriedFromPayload = { exam_id: string, exam_on: string, };

export type PerioExamSummaryPayload = { id: string, exam_on: string, status: string, site_count: number, sites_eligible: number, sites_assessed: number, coverage: PerioCoveragePayload, takes_readings: boolean, carry_source: boolean, };

export type PerioDepthStatePayload = "measured" | "under" | "carried" | "not_recorded" | "tooth_absent" | "tooth_differs";

export type PerioComparedExamPayload = { exam_id: string, exam_on: string, };

export type PerioComparisonCountsPayload = { sites_eligible: number, compared: number, deeper: number, shallower: number, unchanged: number, };

export type PerioComparedSitePayload = { tooth: number, site: PerioSite, depth_mm: number | null, depth_state: PerioDepthStatePayload, previous_depth_mm: number | null, previous_depth_state: PerioDepthStatePayload, change_mm: number | null, cal_mm: number | null, previous_cal_mm: number | null, cal_change_mm: number | null, };

export type PerioComparedToothPayload = { tooth: number, compared: number, mean_change_tenths: number | null, };

export type PerioComparisonPayload = { exam_id: string, exam_on: string, previous: PerioComparedExamPayload | null, counts: PerioComparisonCountsPayload, sites: Array<PerioComparedSitePayload>, teeth: Array<PerioComparedToothPayload>, };

export type ChartEntryStreamPayload = "procedure" | "finding";

export type ChartEntryActionPayload = "completed" | "recorded" | "revised" | "resolved" | "cause_revised" | "entered_in_error";

export type ChartEntryPayload = { id: string, stream: ChartEntryStreamPayload, command_id: string, tooth: string | null, surfaces: string | null, region_kind: string | null, region: string | null, kind: string, material: Material | null, label: string, status: string, date: string, provider: string | null, position: number, undoable_by_reader: boolean, undo_command_id: string | null, allowed_actions: Array<ChartEntryActionPayload>, enter_in_error_refusal: string | null, };

export type ChartStopPayload = { date: string, pinned: boolean, };

export type ChartVisitPayload = { appointment_id: string, office_id: string, chart_id: string, provider_segments: Array<ProviderSegmentPayload>, };

export type ProcedureCodePayload = { id: string, code: string, label: string, treatment_area: string | null, surface_count: number | null, chart_effect: string | null, first_effective_from: string | null, };

export type ProcedureCodeCatalogPayload = { code_edition: string, codes: Array<ProcedureCodePayload>, };

export type OpenPlannedItemPayload = { plan_item_id: string, procedure_code_id: string, label: string, phase: number, material: Material | null, alloy: AlloyGrade | null, target: AnatomicalTargetPayload, };

export type Material = "amalgam" | "composite" | "gold" | "porcelain_ceramic" | "porcelain_fused_to_metal" | "glass_ionomer" | "temporary" | "unknown";

export type AlloyGrade = "high_noble" | "noble" | "base";

export type MissingReason = "extracted" | "congenital" | "exfoliated" | "periodontal" | "caries" | "trauma" | "unknown" | "other";

export type PerioSite = "DB" | "B" | "MB" | "DL" | "L" | "ML";

export type ToothRange = { first: number, last: number, };

export type AnatomicalTargetPayload = { numbering_system: string | null, tooth: string | null, surfaces: string | null, region_kind: string | null, region: string | null, };

export type RecordedFindingPayload = { chart_id: string, finding_type: string, observed_on: string, target: AnatomicalTargetPayload | null, material: Material | null, alloy: AlloyGrade | null, label: string | null, missing_reason: MissingReason | null, missing_tooth_override?: string, };

export type PlannedItemPayload = { procedure_code_id: string, phase: number, target: AnatomicalTargetPayload | null, material: Material | null, alloy: AlloyGrade | null, };

export type CompletedProcedurePayload = { chart_id: string, procedure_code_id: string, service_date: string, provider_id: string, office_id: string, target: AnatomicalTargetPayload, plan_item_id: string | null, material: Material | null, alloy: AlloyGrade | null, missing_tooth_override?: string, appointment_id?: string, };

export type PerioEntryPayload = { teeth: ToothRange, sites: Array<PerioSite>, depth_mm: number | null, bleeding: boolean | null, suppuration?: boolean, recession_mm?: number, fill_empty_only?: boolean, under_threshold?: boolean, mobility?: number, furcation?: number, mgj_mm?: number, mucogingival_defect?: boolean, plaque?: boolean, calculus?: boolean, };

export type PerioGradePayload = "A" | "B" | "C";

export type NewPerioExamPayload = { chart_id: string, exam_on: string, entries: Array<PerioEntryPayload>, expected_revision?: number, resolve_conflict?: boolean, };

export type CarriedPerioExamPayload = { chart_id: string, exam_on: string, from_exam_id: string, };

export type HistoryKindPayload = "allergy" | "medication" | "problem" | "risk_flag" | "vital_sign";

export type DocumentKindPayload = "radiograph" | "photo" | "scan" | "form" | "perio_chart" | "narrative" | "insurance_card" | "cbct" | "other";

export type ImpressionMethodPayload = "impression" | "scan";

export type LabCaseAdvancePayload = "at_lab" | "shipped";

export type DocumentPayload = { id: string, kind: string, media_type: string, status: string, teeth: Array<string>, procedure_id: string | null, provider_name: string | null, acquired_on: string | null, registered_at: string, };

export type ClinicalStreamPayload = { "procedure": string } | { "finding": string } | { "perio_exam": string };

export type CoreCommandPayload = { "command": "record_finding", input: RecordedFindingPayload, } | { "command": "plan_items", items: Array<PlannedItemPayload>, } | { "command": "record_completed_procedure", input: CompletedProcedurePayload, } | { "command": "complete_procedure", input: CompletedProcedurePayload, } | { "command": "record_perio_exam", input: NewPerioExamPayload, } | { "command": "record_perio_readings", input: NewPerioExamPayload, } | { "command": "add_perio_readings", exam_id: string, entries: Array<PerioEntryPayload>, expected_revision?: number, resolve_conflict?: boolean, } | { "command": "revise_perio_exam", exam_id: string, entries: Array<PerioEntryPayload>, reason: string, } | { "command": "stage_perio_exam", exam_id: string, stage: number, grade: PerioGradePayload, } | { "command": "finish_perio_exam", exam_id: string, acknowledge_incomplete: boolean, } | { "command": "record_bone_loss", exam_id: string, bone_loss_pct: number, } | { "command": "revise_missing_reason", finding_id?: string, procedure_id?: string, missing_reason: MissingReason, reason: string, } | { "command": "carry_forward_perio_exam", input: CarriedPerioExamPayload, } | { "command": "undo", undone_command_id: string, reason: string, } | { "command": "enter_in_error", stream: ClinicalStreamPayload, reason: string, } | { "command": "revise_procedure", procedure_id: string, code?: string, target: AnatomicalTargetPayload, reason: string, } | { "command": "set_show_primary_teeth", show: boolean, } | { "command": "undo_show_primary_teeth", undone_command_id: string, } | { "command": "add_note_revision", note_id?: string, body: string, appointment_id?: string, teeth?: Array<string>, reason?: string, } | { "command": "sign_note", note_id: string, revision_hash: string, } | { "command": "record_history", kind: HistoryKindPayload, name: string, detail: string | null, source?: string | null, } | { "command": "revise_history", kind: HistoryKindPayload, id: string, name: string, detail: string | null, source?: string | null, reason: string, } | { "command": "history_entered_in_error", kind: HistoryKindPayload, id: string, reason: string, } | { "command": "history_inactivated", kind: HistoryKindPayload, id: string, reason: string, } | { "command": "premed_taken", } | { "command": "no_known_allergies", } | { "command": "review_history", lists: Array<HistoryKindPayload>, patient_confirmed: boolean, appointment_id?: string, } | { "command": "acknowledge_history", signer_name: string, signer_person_id?: string, signed_on?: string, appointment_id?: string, note?: string, } | { "command": "accept_plan_item", plan_item_id: string, expected_fee_cents?: number, expected_patient_cents?: number, } | { "command": "decline_plan_item", plan_item_id: string, follow_up_on?: string, reason?: string, expected_fee_cents?: number, expected_patient_cents?: number, } | { "command": "set_plan_item_referred", plan_item_id: string, referred: boolean, } | { "command": "set_plan_phase_target", phase: number, target_on?: string, } | { "command": "link_plan_alternatives", item_ids: Array<string>, longevity_notes: Array<string | null>, } | { "command": "send_lab_case", plan_item_ids: Array<string>, lab_id: string, provider_id: string, material: string, shade?: string, impression_on: string, impression_method: ImpressionMethodPayload, due_on: string, appointment_id?: string, } | { "command": "advance_lab_case", lab_case_id: string, stage: LabCaseAdvancePayload, } | { "command": "receive_lab_case", lab_case_id: string, } | { "command": "record_lab_invoice", lab_case_id: string, amount_cents: number, invoice_number?: string, } | { "command": "link_lab_case_visit", lab_case_id: string, appointment_id: string | null, } | { "command": "register_document", relative_path: string, kind: DocumentKindPayload, teeth: Array<string>, procedure_id?: string, provider_id?: string, acquired_on?: string, };

export type CodeAnatomyWarningPayload = { "kind": "target_not_for_treatment_area", treatment_area: string, } | { "kind": "tooth_target_missing" } | { "kind": "surfaces_missing" } | { "kind": "surfaces_not_expected" } | { "kind": "surface_count_mismatch", expected: number, actual: number, };

export type ChartCommandWarning = { "kind": "code_anatomy", item_index: number | null, warning: CodeAnatomyWarningPayload, } | { "kind": "retired_code", item_index: number, retired_in: number, replacement_code_ids: Array<string>, } | { "kind": "clinical", message: string, };

export type PerioWrittenPayload = { tooth: number, site: PerioSite, depth_mm: number | null, under_threshold: boolean, bleeding: boolean | null, suppuration: boolean | null, recession_mm: number | null, };

export type ChartCommandRequest = { idempotency_key: string, commands: Array<CoreCommandPayload>, };

export type ChartCommandResult = { command_id: string, command_ids: Array<string>, undoable: boolean, warnings: Array<ChartCommandWarning>, perio_sites: Array<PerioWrittenPayload>, perio_exam_id?: string, perio_exam_revision?: number, };

export type PostChargesRequest = { idempotency_key: string, procedure_ids: Array<string>, };

export type ChargesPostedPayload = { entry_ids: Array<string>, };

export type PaymentAllocationRequest = { procedure_id: string, amount_cents: number, };

export type TakePaymentRequest = { idempotency_key: string, tender: string, amount_cents: number, source?: string | null, allocations?: Array<PaymentAllocationRequest> | null, };

export type PaymentTakenPayload = { receipt_id: string, allocated_cents: number, credit_cents: number, balance_after_cents: number, };

export type ApplyCreditRequest = { idempotency_key: string, };

export type CreditAppliedPayload = { applied_cents: number, };

export type UnapplyRequest = { idempotency_key: string, reason: string, };

export type UnappliedPayload = { entry_id: string, };

export type RefundRequest = { idempotency_key: string, amount_cents: number, tender: string, reason: string, };

export type RefundedPayload = { refund_id: string, };

export type DepositKindPayload = "bank" | "card";

export type DepositRequest = { idempotency_key: string, office_id: string, kind?: DepositKindPayload | null, amount_cents: number, reason?: string | null, };

export type DepositedPayload = { entry_id: string, };

export type ClosePeriodRequest = { idempotency_key: string, through: string, override_reason?: string | null, };

export type ReopenPeriodRequest = { idempotency_key: string, through: string, reason: string, };

export type CloseBlockerPayload = { kind: string, office_id: string, deposit_kind: string | null, count: number, cents: number, };

export type CloseBlockedPayload = { error: string, message: string, override_allowed: boolean, blockers: Array<CloseBlockerPayload>, };

export type HoursSubjectRequest = { "kind": "office", } | { "kind": "provider", id: string, } | { "kind": "operatory", id: string, };

export type HoursRangeRequest = { starts: string, ends: string, };

export type HoursDayRequest = { weekday: number, ranges: Array<HoursRangeRequest>, };

export type SetHoursRequest = { idempotency_key: string, office_id: string, subject: HoursSubjectRequest, starts_on: string, weeks: Array<Array<HoursDayRequest>>, };

export type UncoveredReservationPayload = { role: ReservationRolePayload, resource_id: string, };

export type StrandedVisitPayload = { appointment_id: string, starts_local: string, uncovered: Array<UncoveredReservationPayload>, };

export type HoursSetPayload = { stranded: Array<StrandedVisitPayload>, };

export type CloseOfficeDayRequest = { idempotency_key: string, on: string, name: string, };

export type OfficeClosedPayload = { on: string, };

export type ClosureVisitPayload = { appointment_id: string, patient_id: string, patient_name: string, starts_local: string, ends_local: string, appointment_type: string | null, };

export type ShiftProviderDayRequest = { idempotency_key: string, minutes: number, until_local: string | null, };

export type ShiftedDayPayload = { shift_id: string, moved: Array<string>, };

export type GiveGoodFaithEstimateRequest = { idempotency_key: string, };

export type GoodFaithLineKindPayload = "visit" | "separate";

export type GoodFaithActionPayload = "give";

export type GoodFaithItemPayload = { kind: GoodFaithLineKindPayload, plan_item_id: string, code: string, description: string, tooth: string | null, fee_cents: number | null, };

export type GoodFaithCopyPayload = { id: string, appointment_id: string, patient_name: string, patient_birth_date: string, practice_name: string, billing_npi: string, tax_id: string, office_address: string, primary_service: string, scheduled_on: string, service_on: string, due_on: string | null, provided_on: string, total_cents: number, items: Array<GoodFaithItemPayload>, };

export type GoodFaithReadPayload = { scheduled_on: string, service_on: string, due_on: string | null, coverage_in_force: boolean, changed: boolean, latest: GoodFaithCopyPayload | null, allowed_actions: Array<GoodFaithActionPayload>, };

export type PeriodClosedPayload = { closed_through: string, };

export type ReverseEntryRequest = { idempotency_key: string, };

export type EntryReversedPayload = { entry_id: string, };

export type ProductionLinePayload = { provider_id: string | null, provider: string, count: number, cents: number, };

export type AdjustmentLinePayload = { account_role: string, count: number, cents: number, };

export type TenderLinePayload = { tender: string, count: number, cents: number, };

export type DepositLinePayload = { entry_id: string, cents: number, undeposited_cents: number, reason: string | null, };

export type CorrectionKindPayload = "charge" | "payment" | "credit_return" | "deposit" | "other";

export type CorrectionLinePayload = { entry_id: string, reverses_id: string, kind: CorrectionKindPayload, cents: number, };

export type ProductionBlockPayload = { total_cents: number, lines: Array<ProductionLinePayload>, };

export type AdjustmentBlockPayload = { total_cents: number, lines: Array<AdjustmentLinePayload>, };

export type TenderBlockPayload = { total_cents: number, lines: Array<TenderLinePayload>, };

export type DepositBlockPayload = { total_cents: number, lines: Array<DepositLinePayload>, };

export type CorrectionBlockPayload = { total_cents: number, lines: Array<CorrectionLinePayload>, };

export type DaySheetPayload = { office_id: string, day: string, closed: boolean, closed_through: string | null, production: ProductionBlockPayload, adjustments: AdjustmentBlockPayload, collections: TenderBlockPayload, refunds: TenderBlockPayload, deposits: DepositBlockPayload, corrections: CorrectionBlockPayload, net_production_cents: number, undeposited_cents: number, bank_undeposited_cents: number, card_undeposited_cents: number, };

export type ReportColumnKindPayload = "text" | "date" | "money" | "count" | "percent";

export type ReportColumnPayload = { key: string, label: string, kind: ReportColumnKindPayload, basis: string | null, phi: boolean, };

export type ReportCellPayload = string | number;

export type ReportRowPayload = { key: string, cells: Array<ReportCellPayload | null>, drill: string | null, patient_id: string | null, };

export type ReportPeriodPayload = { from: string, to: string, label: string, };

export type ReportFilterPayload = { name: string, value: string, label: string, };

export type ReportGroupByOptionPayload = { value: string, label: string, };

export type ReportDefinitionPayload = { term: string, text: string, };

export type ReportPayload = { name: string, title: string, generated_at: string, period: ReportPeriodPayload | null, office_id: string | null, filters: Array<ReportFilterPayload>, columns: Array<ReportColumnPayload>, rows: Array<ReportRowPayload>, totals: Array<ReportCellPayload | null> | null, totals_drill: string | null, definitions: Array<ReportDefinitionPayload>, drilled: boolean, };

export type ReportIndexEntryPayload = { name: string, key: string, title: string, group: string, default_period: string | null, filters: Array<string>, required_filters: Array<string>, group_by: Array<ReportGroupByOptionPayload>, };

export type EntryStatePayload = "standing" | "reversed" | "reversal";

export type EntryActionPayload = "reverse" | "refund" | "unapply" | "waive";

export type LedgerRowKindPayload = "charge" | "late_cancel_fee" | "fee_waiver" | "payment" | "credit_applied" | "unapplied" | "refund" | "write_off" | "insurance_payment" | "insurance_recoupment" | "insurance_unposted" | "reversal";

export type LedgerRowPayload = { kind: LedgerRowKindPayload, occurred_on: string, code: string | null, tooth: string | null, surfaces: string | null, provider: string | null, tender: string | null, payer: string | null, amount_cents: number, procedure_id: string | null, receipt_id: string | null, allocation_id: string | null, late_cancel_fee_id: string | null, entry_id: string, refundable_cents: number | null, reason: string | null, entry_state: EntryStatePayload, reverses_id: string | null, allowed_actions: Array<EntryActionPayload>, entry_total_cents: number, };

export type PendingClaimPayload = { claim_id: string, submitted_at: string | null, };

export type UnchargedProcedurePayload = { procedure_id: string, code: string, tooth: string | null, surfaces: string | null, provider: string, fee_cents: number | null, };

export type SetUpPaymentPlanRequest = { idempotency_key: string, total_cents: number, down_cents: number, monthly_cents: number, monthly_count: number, first_monthly_on: string, };

export type EndPaymentPlanRequest = { idempotency_key: string, reason: string, };

export type PaymentPlanIdPayload = { payment_plan_id: string, };

export type PaymentPlanInstallmentKindPayload = "down" | "monthly";

export type PaymentPlanInstallmentStandingPayload = "paid" | "due" | "missed";

export type PaymentPlanActionPayload = "end";

export type PaymentPlanInstallmentPayload = { position: number, kind: PaymentPlanInstallmentKindPayload, due_on: string, amount_cents: number, paid_cents: number, standing: PaymentPlanInstallmentStandingPayload, };

export type PaymentPlanPayload = { id: string, total_cents: number, paid_cents: number, balance_cents: number, started_on: string, installments: Array<PaymentPlanInstallmentPayload>, allowed_actions: Array<PaymentPlanActionPayload>, };

export type LedgerPayload = { responsible_person_id: string, balance_cents: number, patient_due_cents: number, insurance_pending_cents: number, write_off_pending_cents: number, insurance_estimate_cents: number, write_off_estimate_cents: number, insurance_estimate_basis: BasisPayload | null, pending_claims: Array<PendingClaimPayload>, credit_cents: number, applicable_credit_cents: number, uncharged: Array<UnchargedProcedurePayload>, rows: Array<LedgerRowPayload>, payment_plan: PaymentPlanPayload | null, };

export type FamilyStatementMemberPayload = { patient_id: string, patient_name: string, balance_cents: number, awaiting_insurance_cents: number, insurance_estimate_cents: number, write_off_pending_cents: number, write_off_estimate_cents: number, patient_due_cents: number, };

export type FamilyStatementRowPayload = { patient_id: string | null, patient_name: string, posted_on: string, kind: LedgerRowKindPayload, description: string, code: string | null, tooth: string | null, tender: string | null, payer: string | null, amount_cents: number, entry_id: string, entry_state: EntryStatePayload, };

export type FamilyStatementPendingClaimPayload = { claim_id: string, patient_id: string, patient_name: string, submitted_at: string | null, awaiting_insurance_cents: number, };

export type FamilyStatementPayload = { guarantor_person_id: string, guarantor_name: string, as_of: string, members: Array<FamilyStatementMemberPayload>, rows: Array<FamilyStatementRowPayload>, pending_claims: Array<FamilyStatementPendingClaimPayload>, total_balance_cents: number, total_awaiting_insurance_cents: number, total_insurance_estimate_cents: number, total_write_off_pending_cents: number, total_write_off_estimate_cents: number, total_patient_due_cents: number, credit_cents: number, };

export type CreateClaimRequest = { idempotency_key: string, coverage_id: string, procedure_ids: Array<string>, document_ids?: Array<string>, };

export type PredeterminationMismatchPayload = { procedure_id: string, field: string, approved: string, completed: string, message: string, };

export type ClaimCreatedPayload = { claim_id: string, predetermination_id?: string | null, predetermination_number?: string | null, predetermination_warnings?: Array<PredeterminationMismatchPayload> | null, };

export type AttachClaimDocumentsRequest = { idempotency_key: string, document_ids: Array<string>, };

export type ClaimActionRequest = { idempotency_key: string, };

export type SubmitClaimRequest = { idempotency_key: string, override_reason?: string | null, };

export type RejectClaimRequest = { idempotency_key: string, code: string, text: string, };

export type DenyClaimRequest = { idempotency_key: string, code: string, text: string, appeal_due_on: string, };

export type ClaimEventPayload = { event_id: string, };

export type InsurerMethodPayload = "check" | "eft";

export type EobLineRequest = { procedure_id: string, allowed_cents: number, write_off_cents: number, paid_cents: number, patient_cents: number, open_cents?: number | null, reason_codes?: Array<string> | null, };

export type PostEobRequest = { idempotency_key: string, office_id: string, method?: InsurerMethodPayload | null, from_receipt_id?: string | null, lines: Array<EobLineRequest>, confirmed_displaced_cents?: number | null, balance_billing_override?: string | null, };

export type EobPostedPayload = { receipt_id: string | null, write_off_cents: number, paid_cents: number, patient_cents: number, displaced_cents: number, };

export type HeldPaymentPayload = { receipt_id: string, received_on: string, method: string, remainder_cents: number, };

export type EobDisplacesPayload = { error: string, message: string, displaced_cents: number, };

export type BalanceBillingBlockedPayload = { error: string, message: string, code: string, contracted_allowed_cents: number, attempted_cents: number, overridable: boolean, };

export type RecoupmentRequest = { idempotency_key: string, procedure_id: string, amount_cents: number, method: InsurerMethodPayload, reason_code?: string | null, reason: string, };

export type RecoupmentPostedPayload = { recoupment_id: string, entry_id: string, };

export type ImportRemittanceRequest = { text: string, };

export type RemittanceMethodPayload = "check" | "eft" | "no_payment";

export type ProviderAdjustmentPayload = { code: string, reference: string | null, amount_cents: number, };

export type RemittanceEobLinePayload = { procedure_id: string, code: string, allowed_cents: number, write_off_cents: number, paid_cents: number, patient_cents: number, open_cents: number, reason_codes: Array<string>, };

export type RemittanceOutcomePayload = { "kind": "eob", claim_id: string, carrier: string, office_id: string, method: InsurerMethodPayload, lines: Array<RemittanceEobLinePayload>, } | { "kind": "denial", claim_id: string, carrier: string, code: string, text: string, } | { "kind": "predetermination", request_id: string, coverage_id: string, plan_item_ids: Array<string>, number: string, approved_cents: number, } | { "kind": "by_hand", reason: string, };

export type RemittanceProposalPayload = { control_number: string, idempotency_key: string, patient_id: string | null, patient_name: string, outcome: RemittanceOutcomePayload, };

export type RemittancePayload = { inbox_message_id: string, trace: string, payer_name: string, payer_id: string, method: RemittanceMethodPayload, total_cents: number, paid_on: string, provider_adjustments: Array<ProviderAdjustmentPayload>, proposals: Array<RemittanceProposalPayload>, };

export type ImportedRemittancesPayload = { remittances: Array<RemittancePayload>, };

export type UnpostPaymentRequest = { idempotency_key: string, reason: string, };

export type UnpostedPaymentPayload = { entry_id: string, };

export type ClaimActionPayload = "submit" | "attach" | "reject" | "deny" | "post_eob" | "replace" | "close" | "discard" | "unpost_payment";

export type ClaimKindPayload = "ffs" | "encounter";

export type ClaimCoveragePayload = { coverage_id: string, ordinal: string, carrier: string, plan: string, plan_kind: PlanKindPayload, member_id: string | null, group_number: string | null, effective_from: string, effective_to: string | null, };

export type UnclaimedProcedurePayload = { procedure_id: string, code: string, tooth: string | null, surfaces: string | null, region: string | null, provider: string, fee_cents: number, };

export type UnclaimedDayPayload = { service_date: string, procedures: Array<UnclaimedProcedurePayload>, };

export type ClaimBillingPayload = { billing_npi: string | null, tax_id: string | null, place_of_service: string, };

export type ClaimIdentifiersPayload = { member_id: string | null, group_number: string | null, subscriber: string, relationship: string, };

export type ClaimEobLinePayload = { allowed: number, write_off: number, paid: number, patient: number, reason_codes: Array<string>, };

export type ClaimLinePayload = { line_number: number, procedure_id: string, code: string, service_date: string, tooth: string | null, surfaces: string | null, region: string | null, provider: string, npi: string | null, fee_cents: number, allowed_cents: number, in_network: boolean, billed_cents: number | null, held_write_off_cents: number | null, expected_cents: number | null, expected_basis: BasisPayload, open_cents: number, recoupable_cents: number, eob: ClaimEobLinePayload | null, clinical_warning: string | null, };

export type ClaimProblemPayload = { code: string, severity: string, line_number: number | null, procedure_id: string | null, field: string | null, message: string, suggested_codes: Array<string>, };

export type ClaimRefusalPayload = { kind: string, code: string, text: string, appeal_due_on: string | null, };

export type AttachableDocumentPayload = { document_id: string, kind: string, teeth: Array<string>, procedure_code: string | null, acquired_on: string | null, };

export type ClaimAttachmentPayload = { document_id: string, kind: string, teeth: Array<string>, acquired_on: string | null, sent: boolean, sent_at: string | null, };

export type ClaimPayload = { claim_id: string, claim_kind: ClaimKindPayload, status: string, coverage_ordinal: CoverageOrdinalPayload, carrier: string, plan: string, submitted_at: string | null, fee_cents: number, allowed_cents: number, billing: ClaimBillingPayload, identifiers: ClaimIdentifiersPayload, lines: Array<ClaimLinePayload>, problems: Array<ClaimProblemPayload>, refusal: ClaimRefusalPayload | null, allowed_actions: Array<ClaimActionPayload>, follows_claim_id: string | null, replaces_claim_id: string | null, next_carrier: string | null, held_write_off_cents: number, refused_on: string | null, attachments: Array<ClaimAttachmentPayload>, held_payments: Array<HeldPaymentPayload>, predetermination_id: string | null, predetermination_number: string | null, predetermination_warnings: Array<PredeterminationMismatchPayload>, };

export type PatientClaimsPayload = { coverages: Array<ClaimCoveragePayload>, unclaimed: Array<UnclaimedDayPayload>, claims: Array<ClaimPayload>, historical_claims: Array<ImportedClaimPayload>, };

export type LimitKindPayload = "unknown" | "unlimited" | "amount";

export type ResponsibleRelationshipPayload = "self" | "guardian" | "other";

export type SummaryResponsiblePayload = { name: string, relationship: ResponsibleRelationshipPayload, is_guardian: boolean, };

export type SummaryIdentityPayload = { birth_date: string | null, preferred_name: string | null, sex: string | null, language: string | null, interpreter_needed: boolean, provider_of_record: ProviderOfRecordPayload | null, responsible_party: SummaryResponsiblePayload | null, };

export type SummaryVisitPayload = { starts_local: string, ends_local: string, operatory: string | null, provider: string | null, appointment_type: string | null, procedure_codes: Array<string>, flow: VisitFlowPayload | null, };

export type SummaryCoveragePayload = { plan_name: string, carrier: string, ordinal: CoverageOrdinalPayload, plan_kind: PlanKindPayload, monthly_capitation_cents: number | null, annual_max_kind: LimitKindPayload, annual_max_cents: number | null, deductible_kind: LimitKindPayload, deductible_cents: number | null, };

export type SummaryMoneyPayload = { balance_cents: number, patient_due_cents: number, insurance_pending_cents: number, write_off_pending_cents: number, insurance_estimate_cents: number, write_off_estimate_cents: number, };

export type SummaryRecallPayload = { last_trigger_date: string, due_date: string | null, };

export type SummaryWorstSitePayload = { tooth: number, site: PerioSite, };

export type PerioCoveragePayload = "complete" | "partial";

export type SummaryPerioExamPayload = { id: string, exam_on: string, worst_depth_mm: number | null, worst_site: SummaryWorstSitePayload | null, worst_cal_mm: number | null, worst_cal_site: SummaryWorstSitePayload | null, bleeding_pct_tenths: number | null, bleeding_sites: number, plaque_pct_tenths: number | null, plaque_sites: number, calculus_pct_tenths: number | null, calculus_sites: number, sites_assessed: number, sites_eligible: number, coverage: PerioCoveragePayload, worst_mobility: number | null, mobility_teeth: Array<number>, worst_furcation: number | null, furcation_sites: Array<SummaryWorstSitePayload>, stage: number | null, grade: string | null, };

export type SummaryPlanItemPayload = { plan_item_id: string, code: string, label: string, phase: number, fee_cents: number | null, status: string, decision: SummaryDecisionPayload | null, estimate: SummaryEstimatePayload | null, estimate_basis: BasisPayload | null, allowed_actions: Array<string>, completed_on: string | null, specialist_completed_on: string | null, specialist_completed_by: string | null, target: string | null, alternative_to: string | null, longevity_note: string | null, counted: boolean, };

export type SummaryDecisionPayload = { decision: string, reason: string | null, follow_up_on: string | null, decided_on: string, };

export type SummaryEstimatePayload = { writeoff_cents: number, insurer_cents: number, patient_cents: number, };

export type SummaryPlanPhasePayload = { phase: number, fee_cents: number, target_on: string | null, writeoff_cents: number | null, insurer_cents: number | null, patient_cents: number | null, };

export type SummaryPlanPayload = { version_id: string, items: Array<SummaryPlanItemPayload>, fee_cents: number, phases: Array<SummaryPlanPhasePayload>, max_note: string | null, unaccepted_cents: number, };

export type LabCaseActionPayload = "send" | "acknowledge" | "ship" | "receive" | "invoice" | "link_visit";

export type VisitLabActionPayload = "try_in" | "record_contact";

export type ConvertLabCaseTryInRequest = { idempotency_key: string, appointment_id: string, };

export type LabCaseTryInPayload = { lab_case_id: string, };

export type LabCaseContactOutcomePayload = "told" | "left_message" | "no_answer";

export type RecordLabCaseContactRequest = { idempotency_key: string, appointment_id: string, outcome: LabCaseContactOutcomePayload, };

export type LabCaseContactRecordedPayload = { contact_id: string, };

export type SummaryLabCaseItemPayload = { plan_item_id: string, item_text: string, };

export type SummaryLabCasePayload = { id: string, items: Array<SummaryLabCaseItemPayload>, lab_id: string, lab_name: string, provider_name: string, material: string, shade: string | null, impression_on: string, impression_method: ImpressionMethodPayload, stage: string, due_on: string, sent_on: string, at_lab_on: string | null, shipped_on: string | null, received_on: string | null, cost_cents: number | null, invoice_number: string | null, invoiced_on: string | null, fee_cents: number | null, margin_cents: number | null, visit_date: string | null, visit_date_withheld: boolean, seat_visits: Array<NextVisitPayload>, overdue: boolean, allowed_actions: Array<LabCaseActionPayload>, };

export type SummaryPredeterminationItemPayload = { plan_item_id: string, approved_cents: number | null, patient_portion_cents: number | null, coinsurance_pct: number | null, reduction_reason: string | null, reduced: boolean, };

export type SummaryPredeterminationPayload = { id: string, number: string, plan_name: string, approved_cents: number, patient_portion_cents: number | null, expires_on: string, expired: boolean, plan_item_ids: Array<string>, items: Array<SummaryPredeterminationItemPayload>, };

export type SummaryPredeterminationRequestPayload = { id: string, carrier: string, plan_name: string, sent_on: string, submitted_cents: number, days_outstanding: number, plan_item_ids: Array<string>, document_count: number, };

export type PredeterminationItemResponseRequest = { plan_item_id: string, approved_cents: number, patient_portion_cents: number, coinsurance_pct?: number | null, reduction_reason?: string | null, };

export type RecordPredeterminationRequest = { idempotency_key: string, coverage_id: string, plan_item_ids: Array<string>, number: string, approved_cents: number, expires_on: string, request_id?: string | null, patient_portion_cents?: number | null, items?: Array<PredeterminationItemResponseRequest> | null, };

export type PredeterminationRecordedPayload = { predetermination_id: string, };

export type PredeterminationRequiredPayload = { error: string, message: string, planned_total_cents: number, threshold_cents: number, overridable: boolean, };

export type RequestPredeterminationRequest = { idempotency_key: string, coverage_id: string, plan_item_ids: Array<string>, document_ids: Array<string>, narrative: string, };

export type PredeterminationRequestRecordedPayload = { request_id: string, };

export type SummaryConditionPayload = { name: string, recorded_on: string, };

export type BookablePlanItemPayload = { plan_item_id: string, code: string, label: string, phase: number, target: string | null, appointment_type_id: string | null, sent_lab_due_on: string | null, expired_predetermination_on: string | null, };

export type BookingHistoryPayload = { last_visit_on: string | null, last_hygienist: string | null, last_radiograph_on: string | null, };

export type ChartSummaryPayload = { identity: SummaryIdentityPayload, visit: SummaryVisitPayload | null, visit_withheld: boolean, coverage: Array<SummaryCoveragePayload>, money: SummaryMoneyPayload | null, recall: SummaryRecallPayload | null, next_visit: NextVisitPayload | null, next_visit_withheld: boolean, perio_exams: Array<SummaryPerioExamPayload>, plan: SummaryPlanPayload | null, lab_cases: Array<SummaryLabCasePayload>, outgoing_referrals: Array<OutgoingReferralPayload>, predeterminations: Array<SummaryPredeterminationPayload>, predetermination_requests: Array<SummaryPredeterminationRequestPayload>, conditions: Array<SummaryConditionPayload>, missing_forms_count: number | null, perio_maintenance_status: PerioMaintenanceStatusPayload, };

export type ChartEstimatePayload = { chart_id: string, patient_id: string, calculated_at: string, coverages: Array<EstimateCoveragePayload>, lines: Array<EstimateLinePayload>, totals: EstimateTotalsPayload, };

export type EstimateLinePayload = { plan_item_id: string, code: string, label: string, target: string | null, phase: number, fee_cents: number | null, allowed_cents: number | null, writeoff_cents: number | null, insurer_cents: number | null, patient_cents: number | null, basis: BasisPayload | null, };

export type EstimateTotalsPayload = { fee_cents: number, writeoff_cents: number | null, insurer_cents: number | null, patient_cents: number | null, };

export type AnnualMaxSourcePayload = "payer" | "eob_correction" | "practice";

export type AccumulatorScopePayload = "patient" | "family";

export type CorrectAccumulatorRequest = { idempotency_key: string, scope: AccumulatorScopePayload, benefit_year_start?: string | null, used_cents: number, source: string, note?: string | null, };

export type AccumulatorCorrectionPayload = { adjustment_id: string, used_cents: number, remaining_cents: number, source: string, };

export type EstimateCoveragePayload = { coverage_id: string, ordinal: CoverageOrdinalPayload, carrier_name: string, plan_name: string, plan_kind: PlanKindPayload, monthly_capitation_cents: number | null, member_id: string | null, in_network: boolean, verified_on: string | null, verification_outcome: VerificationOutcomePayload | null, annual_max_source: AnnualMaxSourcePayload | null, annual_max_source_detail: string | null, annual_max_used_cents: number | null, annual_max_remaining_cents: number | null, family_annual_max_cents: number | null, family_annual_max_used_cents: number | null, family_annual_max_remaining_cents: number | null, };

export type FeeScheduleSummaryPayload = { id: string, name: string, };

export type ProcedureCodeSummaryPayload = { id: string, code: string, label: string, };

export type SetFeeRequest = { idempotency_key: string, procedure_code_id: string, effective_from: string, amount_cents: number, office_id?: string | null, provider_id?: string | null, };

export type FeeSetPayload = { fee_schedule_id: string, procedure_code_id: string, effective_from: string, amount_cents: number, };

export type EnrolMembershipRequest = { discount_plan_id: string, office_id: string, idempotency_key: string, };

export type MembershipActionPayload = "enrol" | "renew";

export type MembershipPlanPayload = { id: string, name: string, fee_cents: number | null, discount_percent: number, };

export type MembershipTermPayload = { plan: string, from: string, to: string | null, fee_open_cents: number, charged: boolean, };

export type PatientMembershipPayload = { plans: Array<MembershipPlanPayload>, term: MembershipTermPayload | null, allowed_actions: Array<MembershipActionPayload>, };

export type EnrolledMembershipPayload = { subscription_id: string, plan: string, from: string, to: string, fee_procedure_id: string, fee_cents: number, };

export type NetworkProviderPayload = { id: string, name: string, role: string | null, };

export type NetworkPlanPayload = { insurance_plan_id: string, carrier_name: string, plan_name: string, has_allowed_schedule: boolean, };

export type ProviderPlanNetworkStatusPayload = { provider_id: string, insurance_plan_id: string, in_network: boolean, };

export type ProviderPlanNetworksPayload = { providers: Array<NetworkProviderPayload>, plans: Array<NetworkPlanPayload>, statuses: Array<ProviderPlanNetworkStatusPayload>, };

export type SetProviderPlanNetworkRequest = { idempotency_key: string, provider_id: string, insurance_plan_id: string, in_network: boolean, };

export type CommunicationChannelPayload = "text" | "phone" | "email" | "mail";

export type CommunicationPreferencePayload = { preferred_channel: CommunicationChannelPayload, allow_voicemail: boolean, captured_on: string, };

export type MarketingConsentPayload = { opted_out: boolean, occurred_at: string, };

export type SetCommunicationPreferenceRequest = { idempotency_key: string, preferred_channel: CommunicationChannelPayload, allow_voicemail: boolean, };

export type SetMarketingConsentRequest = { idempotency_key: string, opted_out: boolean, };

export type SendMarketingMessageRequest = { idempotency_key: string, channel: CommunicationChannelPayload, };

export type MarketingMessageSentPayload = { message_id: string, channel: CommunicationChannelPayload, };

export type CampaignRecipientPayload = { patient_id: string, patient_name: string, due_date: string, channel: CommunicationChannelPayload | null, allow_voicemail: boolean, delivery_rule: string | null, };

export type ReminderTargetPayload = { appointment_id: string, patient_id: string, channel: CommunicationChannelPayload | null, allow_voicemail: boolean, captured_on: string | null, delivery_rule: string | null, marketing_opted_out: boolean, };

export type FormTypePayload = "hipaa_acknowledgment" | "financial_policy" | "treatment_consent";

export type HipaaRefusalReasonPayload = "patient_refused" | "emergency" | "communication_barrier" | "other";

export type FormStatusPayload = { "status": "on_file", form_type: FormTypePayload, form_signature_id: string, document_id: string, signed_on: string, signer_name: string, signer_person_id: string | null, filed_at: string, filed_by: string, filed_from: string, } | { "status": "declined", form_type: FormTypePayload, form_signature_id: string, refusal_reason: HipaaRefusalReasonPayload, refusal_note: string | null, signed_on: string, filed_at: string, filed_by: string, filed_from: string, } | { "status": "missing", form_type: FormTypePayload, };

export type PatientFormsPayload = { forms: Array<FormStatusPayload>, missing_count: number, };

export type FileSignedFormRequest = { idempotency_key: string, relative_path: string, form_type: FormTypePayload, signer_name: string, signer_person_id: string | null, signed_on: string, };

export type FiledFormPayload = { form_signature_id: string, document_id: string, };

export type RecordHipaaRefusalRequest = { idempotency_key: string, reason: HipaaRefusalReasonPayload, note: string | null, signed_on: string, };

export type RecordedHipaaRefusalPayload = { form_signature_id: string, };

export type PregnancyCategory = "A" | "B" | "C" | "D" | "X";

export type DeaSchedule = "II" | "III" | "IV" | "V";

export type CheckPrescriptionRequest = { drug_name: string, pregnancy_category: PregnancyCategory | null, dea_schedule: DeaSchedule | null, };

export type AllergyAlertPayload = { allergen: string, reaction: string | null, message: string, };

export type PregnancyWarningPayload = { category: PregnancyCategory, message: string, };

export type PrescriptionSafetyPayload = { allergy_alerts: Array<AllergyAlertPayload>, pregnancy_warning: PregnancyWarningPayload | null, pregnancy_category: PregnancyCategory | null, dea_schedule: DeaSchedule | null, requires_allergy_override: boolean, requires_pregnancy_acknowledgment: boolean, };

export type WritePrescriptionRequest = { idempotency_key: string, drug_name: string, strength: string, directions: string, quantity: string, refills: number, dea_schedule: DeaSchedule | null, pregnancy_category: PregnancyCategory | null, prescriber_provider_id: string | null, office_id: string | null, allergy_override_reason: string | null, pregnancy_warning_acknowledged: boolean, };

export type AnnotatePrescriptionRequest = { idempotency_key: string, note: string, };

export type PrescriptionAnnotationPayload = { id: string, prescription_id: string, note: string, annotated_by_user_id: string, annotated_by_name: string, annotated_at: string, };

export type PrescriptionPayload = { id: string, chart_id: string, patient_id: string, office_id: string, prescriber_provider_id: string, prescriber_name: string, prescribed_by_user_id: string, prescribed_by_name: string, drug_name: string, strength: string, directions: string, quantity: string, refills: number, dea_schedule: DeaSchedule | null, pregnancy_category: PregnancyCategory | null, status: string, written_on: string, signed_at: string, allergy_override_allergen: string | null, allergy_override_reaction: string | null, allergy_override_reason: string | null, pregnancy_warning_acknowledged: boolean, pregnancy_warning_text: string | null, annotations: Array<PrescriptionAnnotationPayload>, };

export type AllergyConflictPayload = { error: string, message: string, alerts: Array<AllergyAlertPayload>, };

export type PregnancyRiskConflictPayload = { error: string, message: string, warning: PregnancyWarningPayload, };

export type ReferralDirectionPayload = "outgoing" | "incoming" | "both";

export type ReferralUrgencyPayload = "routine" | "soon" | "urgent";

export type ReferralStatePayload = "sent" | "scheduled" | "completed" | "lost";

export type ReferralStatusUpdatePayload = "scheduled" | "lost";

export type ReferralActionPayload = "schedule" | "complete" | "mark_lost";

export type ReferralProviderPayload = { id: string, name: string, specialty: string, practice_name: string | null, phone: string | null, email: string | null, direction: ReferralDirectionPayload, referral_source_id: string | null, retired: boolean, };

export type SetReferralProviderRequest = { idempotency_key: string, id?: string | null, name: string, specialty: string, practice_name?: string | null, phone?: string | null, email?: string | null, direction: ReferralDirectionPayload, retired: boolean, };

export type ReferralProviderSetPayload = { id: string, referral_source_id: string | null, };

export type CreateOutgoingReferralRequest = { idempotency_key: string, recipient_provider_id: string, referring_provider_id: string, plan_item_id?: string | null, tooth?: string | null, reason: string, urgency: ReferralUrgencyPayload, sent_on?: string | null, document_ids: Array<string>, note_id?: string | null, coverage_id?: string | null, attach_active_coverage: boolean, };

export type OutgoingReferralCreatedPayload = { id: string, };

export type UpdateOutgoingReferralStatusRequest = { idempotency_key: string, status: ReferralStatusUpdatePayload, scheduled_on?: string | null, };

export type FileSpecialistReportRequest = { idempotency_key: string, completed_on: string, report_summary: string, report_document_id?: string | null, };

export type OutgoingReferralUpdatedPayload = { id: string, status: ReferralStatePayload, };

export type ReferralDocumentSummaryPayload = { document_id: string, kind: string, relative_path: string, teeth: Array<string>, acquired_on: string | null, };

export type OutgoingReferralPayload = { id: string, chart_id: string, patient_id: string, office_id: string, recipient_provider_id: string, recipient_name: string, recipient_specialty: string, recipient_practice_name: string | null, referring_provider_id: string, referring_provider_name: string, plan_item_id: string | null, plan_item_text: string | null, tooth: string | null, reason: string, urgency: ReferralUrgencyPayload, status: ReferralStatePayload, sent_on: string, scheduled_on: string | null, completed_on: string | null, note_id: string | null, coverage_id: string | null, insurance_summary: string | null, perio_diagnosis_summary: string | null, documents: Array<ReferralDocumentSummaryPayload>, report_document_id: string | null, report_summary: string | null, allowed_actions: Array<ReferralActionPayload>, };

export type RecordIncomingReferralRequest = { idempotency_key: string, referring_provider_id: string, reason?: string | null, received_on?: string | null, };

export type IncomingReferralCreatedPayload = { id: string, referral_source_id: string, };

export type IncomingReferralPayload = { id: string, patient_id: string, office_id: string, referring_provider_id: string, referring_provider_name: string, referring_provider_specialty: string, referring_provider_practice_name: string | null, referral_source_id: string, referral_source_name: string, reason: string | null, received_on: string, consult_report_sent_on: string | null, consult_report_summary: string | null, consult_report_sent_by_name: string | null, };

export type SendConsultReportRequest = { idempotency_key: string, summary: string, sent_on?: string | null, };

export type ConsultReportSentPayload = { id: string, sent_on: string, };

export type PracticePoliciesPayload = { late_cancel_hours: number, late_cancel_fee_cents: number, late_cancel_fee_code: string, long_visit_threshold_minutes: number, long_visit_deposit_cents: number, forbid_delete_finalized_perio: boolean, };

export type SetPracticePoliciesRequest = { idempotency_key: string, late_cancel_hours: number, late_cancel_fee_cents: number, late_cancel_fee_code: string, long_visit_threshold_minutes: number, long_visit_deposit_cents: number, forbid_delete_finalized_perio?: boolean, };

export type WaitlistPriorityPayload = "urgent" | "normal";

export type AddWaitlistEntryRequest = { idempotency_key: string, office_id: string, patient_id: string, provider_id: string | null, appointment_type_id: string | null, needed_minutes: number, priority: WaitlistPriorityPayload, notes: string | null, };

export type WaitlistEntryAddedPayload = { entry_id: string, };

export type WaitlistEntryRemovedPayload = { entry_id: string, };

export type WaitlistActionRequest = { idempotency_key: string, };

export type WaitlistEntryPayload = { id: string, position: number, office_id: string, patient_id: string, patient_name: string, chart_id: string, provider_id: string | null, provider_name: string | null, appointment_type_id: string | null, appointment_type_name: string | null, needed_minutes: number, priority: WaitlistPriorityPayload, notes: string | null, status: string, added_at: string, booked_appointment_id: string | null, };

export type WaitlistOfferPayload = { id: string, waitlist_entry_id: string, source_appointment_id: string, office_id: string, patient_id: string, patient_name: string, starts_local: string, ends_local: string, operatory_id: string | null, operatory_name: string | null, provider_id: string | null, provider_name: string | null, offer_order: number, status: string, allowed_actions: Array<string>, offered_at: string | null, responded_at: string | null, booked_appointment_id: string | null, };

export type WaitlistBoardPayload = { office_id: string, entries: Array<WaitlistEntryPayload>, offers: Array<WaitlistOfferPayload>, };

export type AcceptedWaitlistOfferPayload = { offer_id: string, waitlist_entry_id: string, appointment_id: string, };

export type DeclinedWaitlistOfferPayload = { offer_id: string, next_offer_id: string | null, };

export type WaiveLateCancelFeeRequest = { idempotency_key: string, reason: string, };

export type LateCancelFeePayload = { id: string, appointment_id: string, patient_id: string, office_id: string, journal_entry_id: string, amount_cents: number, code: string, note: string, waived_at: string | null, waived_by: string | null, waive_reason: string | null, waive_journal_entry_id: string | null, };

export type AppointmentDepositPayload = { id: string, appointment_id: string, status: string, allowed_actions: Array<string>, held: boolean, required_cents: number, collected_cents: number, receipt_id: string | null, policy_notice: string, confirmation_text: string | null, collected_at: string | null, applied_at: string | null, };

export type CollectDepositRequest = { idempotency_key: string, amount_cents: number, method: string, source: string | null, };

export type ApplyDepositRequest = { idempotency_key: string, };

export type DepositAppliedPayload = { appointment_id: string, applied_cents: number, };

export type CancelAppointmentPayload = { event_id: string, late_cancel_fee_id: string | null, late_cancel_fee_cents: number | null, waitlist_offers_created: number, };

export type PerioQuadrant = "UR" | "UL" | "LL" | "LR";

export type SrpDecisionKind = "accepted" | "overridden";

export type SrpDecisionRecordPayload = { decision: SrpDecisionKind, plan_item_id: string | null, override_reason: string | null, decided_by_name: string, decided_at: string, };

export type SrpQuadrantRecommendationPayload = { quadrant: PerioQuadrant, code: string, qualifying_teeth: Array<number>, qualifying_tooth_count: number, decision: SrpDecisionRecordPayload | null, };

export type DecideSrpRecommendationRequest = { idempotency_key: string, quadrant: PerioQuadrant, decision: SrpDecisionKind, override_reason: string | null, };

export type SrpDecisionOutcomePayload = { decision_id: string, plan_item_id: string | null, };

export type PerioMaintenanceStatusPayload = { active_perio: boolean, recommended_code: string | null, latest_srp_on: string | null, maintenance_payable_on: string | null, wait_weeks: number, recall_default_months: number, };

export type PerioSiteConflictPayload = { error: string, message: string, tooth: number, site: PerioSite, committed_depth_mm: number | null, attempted_depth_mm: number | null, current_revision: number, };

export type PerioSnapshotSitePayload = { tooth: number, site: PerioSite, depth_mm: number | null, under_threshold: boolean, bleeding: boolean, suppuration: boolean, recession_mm: number | null, cal_mm: number | null, furcation: number | null, mgj_mm: number | null, mucogingival_defect: boolean, plaque: boolean, calculus: boolean, };

export type PerioSnapshotToothPayload = { tooth: number, mobility: number | null, facial_max_recession_mm: number | null, lingual_max_recession_mm: number | null, };

export type PerioExamSnapshotPayload = { status: string, recorded_at: string, finished_at: string | null, stage: number | null, grade: string | null, bone_loss_pct: number | null, sites: Array<PerioSnapshotSitePayload>, teeth: Array<PerioSnapshotToothPayload>, };

export type PerioRevisionChangePayload = { tooth: number, site: PerioSite | null, field: string, before: string | null, after: string | null, };

export type PerioRevisionRecordPayload = { event_id: string, recorded_at: string, actor_user_id: string, actor_name: string, reason: string, changes: Array<PerioRevisionChangePayload>, };

export type PerioExamVersionsPayload = { exam_id: string, chart_id: string, exam_on: string, revision: number, original_finalized: PerioExamSnapshotPayload | null, current: PerioExamSnapshotPayload, revisions: Array<PerioRevisionRecordPayload>, };

export type ImportedClaimPayload = { id: string, source_system: string, source_claim_id: string, carrier_name: string, service_date: string, submitted_on: string | null, status: string, billed_cents: number, paid_cents: number, patient_cents: number, note: string | null, imported_at: string, };

export type PracticeExportRequest = { idempotency_key: string, };

export type ExportTableCountPayload = { name: string, row_count: number, };

export type ExportDocumentManifestRowPayload = { id: string, patient_id: string, chart_id: string, kind: string, status: string, relative_path: string, recorded_sha256: string, teeth: string, procedure_id: string, acquired_on: string, media_type: string, };

export type PracticeExportCountsPayload = { patients: number, persons: number, guardians: number, coverages: number, insurance_plans: number, appointments: number, treatment_plans: number, procedures: number, clinical_notes: number, perio_exams: number, medical_history_entries: number, consents: number, prescriptions: number, referrals: number, journal_entries: number, journal_lines: number, receipts: number, refunds: number, recoupments: number, documents: number, imported_claims: number, };

export type PracticeExportPayload = { export_id: string, exported_at: string, practice_name: string, format: string, reconciliation_ok: boolean, ledger_balanced: boolean, receivable_cents: number, ar_report_cents: number, counts: PracticeExportCountsPayload, tables: Array<ExportTableCountPayload>, documents_manifest: Array<ExportDocumentManifestRowPayload>, dictionary_markdown: string, };

export type OnlineBookingRulePayload = { id: string, office_id: string, appointment_type_id: string, appointment_type_name: string, default_minutes: number | null, enabled: boolean, earliest_time: string, latest_time: string, require_in_network: boolean, require_pre_arrival_forms: boolean, };

export type SetOnlineBookingRuleRequest = { idempotency_key: string, office_id: string, appointment_type_id: string, enabled: boolean, earliest_time: string, latest_time: string, require_in_network: boolean, require_pre_arrival_forms: boolean, };

export type OnlineBookingSlotPayload = { appointment_type_id: string, appointment_type_name: string, starts_local: string, minutes: number, provider_id: string, provider_name: string, operatory_id: string, operatory_name: string, exam_dentist_id: string | null, in_network: boolean | null, };

export type OnlineBookingOpeningsPayload = { released_types: Array<OnlineBookingRulePayload>, slots: Array<OnlineBookingSlotPayload>, truncated: boolean, };

export type WebIntakeRequestStatusPayload = "pending" | "accepted" | "declined";

export type WebIntakeRequestPayload = { id: string, office_id: string, first_name: string, last_name: string, birth_date: string, mobile_phone: string | null, email: string | null, chief_concern: string | null, requested_appointment_type_id: string, requested_appointment_type_name: string, default_minutes: number | null, requested_provider_id: string | null, requested_provider_name: string | null, requested_starts_local: string | null, insurance_plan_id: string | null, insurance_plan_name: string | null, member_id: string | null, group_number: string | null, has_card_front: boolean, has_card_back: boolean, pre_arrival_forms_completed: boolean, status: WebIntakeRequestStatusPayload, allowed_actions: Array<string>, submitted_at: string, patient_id: string | null, appointment_id: string | null, decided_at: string | null, decided_by: string | null, matched_patient_reliability: ReliabilitySummaryPayload | null, };

export type SubmitWebIntakeRequest = { idempotency_key: string, office_id: string, first_name: string, last_name: string, birth_date: string, mobile_phone: string | null, email: string | null, chief_concern: string | null, requested_appointment_type_id: string, requested_provider_id: string | null, requested_starts_local: string | null, insurance_plan_id: string | null, member_id: string | null, group_number: string | null, card_front_base64: string | null, card_back_base64: string | null, pre_arrival_forms_completed: boolean, };

export type AcceptWebIntakeRequestBody = { idempotency_key: string, starts_local: string, minutes: number, operatory_id: string, provider_id: string | null, exam_dentist_id: string | null, double_booking_override: string | null, reliability_override?: ReliabilityOverrideRequest | null, };

export type AcceptedWebIntakeRequestPayload = { request_id: string, patient_id: string, person_id: string, chart_id: string, appointment_id: string, coverage_id: string | null, card_document_ids: Array<string>, };

export type DeclineWebIntakeRequestBody = { idempotency_key: string, };

export type OnlineFormAttestationPayload = { form_type: FormTypePayload, signer_name: string, signed_on: string | null, filed_from: string | null, document_base64: string | null, };

export type CreateOnlineBookingRequest = { idempotency_key: string, office_id: string, appointment_type_id: string, starts_local: string, minutes: number | null, provider_id: string, operatory_id: string, exam_dentist_id: string | null, first_name: string, last_name: string, birth_date: string, mobile_phone: string | null, email: string | null, chief_concern: string | null, insurance_plan_id: string | null, member_id: string | null, group_number: string | null, card_front_base64: string | null, card_back_base64: string | null, completed_forms: Array<OnlineFormAttestationPayload>, };

export type CreatedOnlineBookingPayload = { request_id: string, patient_id: string, person_id: string, chart_id: string, appointment_id: string, coverage_id: string | null, card_document_ids: Array<string>, form_signature_ids: Array<string>, missing_forms_count: number, };

export type CreateApiClientRequest = { idempotency_key: string, name: string, scopes: Array<string>, office_id: string | null, acting_user_id: string | null, rate_limit_per_minute: number | null, sandbox: boolean, };

export type ApiClientActionRequest = { idempotency_key: string, };

export type CreatedApiClientPayload = { id: string, name: string, key_prefix: string, token: string | null, scopes: Array<string>, office_id: string | null, rate_limit_per_minute: number, sandbox: boolean, created_at: string, };

export type ApiClientLogPayload = { id: string, method: string, path: string, status: number, rate_limited: boolean, occurred_at: string, };

export type ApiClientPayload = { id: string, name: string, key_prefix: string, scopes: Array<string>, office_id: string | null, office_name: string | null, rate_limit_per_minute: number, sandbox: boolean, created_at: string, revoked_at: string | null, total_requests: number, rate_limited_requests: number, recent_logs: Array<ApiClientLogPayload>, };

export type ApiClientRevokedPayload = { id: string, };

export type IntegrationActionPayload = "rerun" | "pause" | "resume";

export type SyncRecordActionPayload = "rerun";

export type IntegrationAlertPayload = { id: number, user_id: string, user_name: string, role_name: string, message: string, created_at: string, read_at: string | null, };

export type IntegrationSyncRecordPayload = { id: string, entity_type: string, entity_id: string, status: string, error_message: string | null, attempts: number, last_attempt_at: string | null, synced_at: string | null, allowed_actions: Array<SyncRecordActionPayload>, };

export type IntegrationPayload = { id: string, name: string, kind: string, alert_role_name: string, status: string, last_success_at: string | null, last_failure_at: string | null, last_error: string | null, allowed_actions: Array<IntegrationActionPayload>, unsynced_records: Array<IntegrationSyncRecordPayload>, active_alerts: Array<IntegrationAlertPayload>, };

export type IntegrationActionRequest = { idempotency_key: string, };

export type IntegrationRerunPayload = { integration_id: string, rerun_count: number, status: string, last_success_at: string, };

export type IntegrationStatePayload = { integration_id: string, status: string, };

export type TlsRebindRemediationPayload = { summary: string, dnsmasq: string, fritzbox: string, pfsense_opnsense: string, dhcp_alternative: string, };

export type TlsStatusPayload = { enabled: boolean, hostname: string | null, self_check_ok: boolean, fallback_banner: string | null, expires_at: string | null, days_remaining: number | null, renewal_warning: string | null, rebind_remediation: TlsRebindRemediationPayload | null, };

export type RecordHeartbeatRequest = { idempotency_key: string, office_pc_id: string, office_id: string, office_clock_utc: string, limit_ms: number | null, };

export type HeartbeatStatusPayload = { id: string, office_pc_id: string, office_id: string, office_clock_utc: string, server_clock_utc: string, skew_ms: number, limit_ms: number, exceeds_limit: boolean, offline_writes_blocked: boolean, tray_warning: string | null, recorded_at: string, };

export type OfficeClockStatusPayload = { office_id: string, office_pc_id: string, skew_ms: number | null, limit_ms: number, offline_writes_blocked: boolean, tray_warning: string | null, last_heartbeat_at: string | null, office_clock_utc: string | null, server_clock_utc: string | null, };

export type OfflineCommandInstantPayload = { command_id: string, operation: string, raw_received_at: string, skew_ms: number, corrected_received_at: string, flagged: boolean, };

export type OfflineClockSkewExceededPayload = { error: string, message: string, office_pc_id: string, skew_ms: number, limit_ms: number, };

export type MenuOverlayPayload = { overlay: Record<string, unknown> | null, };

export type SetMenuOverlayRequest = { idempotency_key?: string, overlay: Record<string, unknown> | null, };

export type PerioThresholdsPayload = { perio_warn_mm: number, perio_alert_mm: number, };

export type SetPerioThresholdsRequest = { idempotency_key?: string, perio_warn_mm: number, perio_alert_mm: number, };

export type AnalyticsGoalsPayload = { monthly_production_goal_cents: number | null, collection_rate_target_pct: number | null, case_acceptance_target_pct: number | null, hygiene_reappointment_target_pct: number | null, schedule_utilization_target_pct: number | null, no_show_rate_max_pct: number | null, };

export type SetAnalyticsGoalsRequest = { idempotency_key?: string, monthly_production_goal_cents?: number | null, collection_rate_target_pct?: number | null, case_acceptance_target_pct?: number | null, hygiene_reappointment_target_pct?: number | null, schedule_utilization_target_pct?: number | null, no_show_rate_max_pct?: number | null, };

export type HuddleYesterdayPayload = { date: string, completed_count: number, cancelled_count: number, no_show_count: number, completed_production_cents: number, };

export type HuddleProviderSummaryPayload = { provider_id: string, provider_name: string, appointment_count: number, booked_minutes: number, };

export type HuddleVisitHighlightPayload = { appointment_id: string, patient_id: string, patient_name: string, starts_local: string, status: string, confirmation: string, balance_cents: number | null, missing_forms_count: number | null, effective_misses: number | null, flags: Array<string>, };

export type MorningHuddlePayload = { office_id: string, office_name: string, timezone: string, date: string, scheduled_count: number, confirmed_count: number, unconfirmed_count: number, asap_count: number, medical_alert_count: number, verify_coverage_count: number, missing_forms_count: number, lab_ready_count: number, lab_overdue_count: number, low_reliability_count: number, total_patient_balance_cents: number, scheduled_production_cents: number | null, daily_production_goal_cents: number | null, cancelled_production_cents: number, booked_minutes: number, available_minutes: number, open_minutes: number, utilization_pct_bp: number, yesterday: HuddleYesterdayPayload, provider_summaries: Array<HuddleProviderSummaryPayload>, highlights: Array<HuddleVisitHighlightPayload>, };

export type KpiComparisonPayload = { current: number | null, prior: number | null, delta: number | null, target: number | null, };

export type PracticeScorecardPayload = { period: ReportPeriodPayload, prior_period: ReportPeriodPayload, office_id: string | null, includes_financial: boolean, goals: AnalyticsGoalsPayload, gross_production_cents: KpiComparisonPayload, net_production_cents: KpiComparisonPayload, net_collections_cents: KpiComparisonPayload, collection_rate_bp: KpiComparisonPayload, case_acceptance_rate_bp: KpiComparisonPayload, case_acceptance_presented_cents: KpiComparisonPayload, case_acceptance_accepted_cents: KpiComparisonPayload, hygiene_reappointment_bp: KpiComparisonPayload, hygiene_production_share_bp: KpiComparisonPayload, schedule_utilization_bp: KpiComparisonPayload, completed_utilization_bp: KpiComparisonPayload, no_show_rate_bp: KpiComparisonPayload, new_patients_count: KpiComparisonPayload, active_patient_retention_bp: KpiComparisonPayload, active_patients_count: KpiComparisonPayload, ar_total_cents: number | null, ar_over_90_cents: number | null, ar_over_90_pct_bp: number | null, };

export type ScorecardMonthPointPayload = { month: string, label: string, from: string, to: string, gross_production_cents: number | null, net_production_cents: number | null, net_collections_cents: number | null, collection_rate_bp: number | null, case_acceptance_rate_bp: number | null, case_acceptance_presented_cents: number | null, case_acceptance_accepted_cents: number | null, hygiene_reappointment_bp: number | null, hygiene_production_share_bp: number | null, schedule_utilization_bp: number | null, completed_utilization_bp: number | null, no_show_rate_bp: number | null, new_patients_count: number | null, };

export type PracticeScorecardTrendsPayload = { scorecard: PracticeScorecardPayload, months: Array<ScorecardMonthPointPayload>, };

export type WebSubmissionKindPayload = "online_booking" | "intake_form";

export type WebSubmissionOutcomePayload = "pending" | "matched_existing" | "created_new" | "booked" | "declined";

export type WebSubmissionActionPayload = "match_existing" | "create_patient" | "decline";

export type StageWebSubmissionRequest = { office_id: string, source: string, external_id: string, kind: WebSubmissionKindPayload, raw_json: string, };

export type StagedSubmissionPayload = { id: string, deduplicated: boolean, };

export type WebSubmissionPayload = { id: string, office_id: string, source: string, external_id: string, kind: WebSubmissionKindPayload, raw_json: string, received_at: string, processed_command_id: string | null, outcome: WebSubmissionOutcomePayload, allowed_actions: Array<WebSubmissionActionPayload>, matched_person_id: string | null, matched_patient_id: string | null, booked_appointment_id: string | null, matched_patient_reliability: ReliabilitySummaryPayload | null, };

export type SubmissionBookingRequest = { appointment_type_id: string, starts_local: string, minutes: number, operatory_id: string, provider_id: string, exam_dentist_id?: string, double_booking_override?: string, reliability_override?: ReliabilityOverrideRequest | null, };

export type ProcessWebSubmissionAction = { "action": "match_person", person_id: string, patient_id?: string, } | { "action": "create_patient", person: RegisterPersonPayload, responsible_person_id?: string, duplicate_override?: string, referral_source_id?: string, referral_note?: string, referring_provider_id?: string, incoming_referral_reason?: string, };

export type ProcessWebSubmissionRequest = { idempotency_key: string, resolution: ProcessWebSubmissionAction, booking?: SubmissionBookingRequest, };

export type ProcessedWebSubmissionPayload = { submission: WebSubmissionPayload, command_id: string, matched_person_id: string, matched_patient_id: string | null, chart_id: string | null, booked_appointment_id: string | null, warnings: Array<ZoneWarningPayload>, reliability_warning?: ReliabilityWarningPayload, };

export type DeclineWebSubmissionRequest = { idempotency_key: string, reason: string, };

export type OverallReplicationStatusPayload = "disabled" | "healthy" | "lagging" | "stopped";

export type PracticeReplicationStatePayload = "healthy" | "lagging" | "stopped";

export type ReplicationAlertSeverityPayload = "warning" | "critical";

export type PracticeReplicationStatusPayload = { practice_id: string, s3_path: string, state: PracticeReplicationStatePayload, lag_seconds: number | null, last_sync_at: string | null, txid: number | null, shadow_wal_size_bytes: number | null, sync_count: number, sync_error_count: number, reason: string | null, };

export type ReplicationAlertPayload = { practice_id: string, severity: ReplicationAlertSeverityPayload, state: PracticeReplicationStatePayload, lag_seconds: number | null, message: string, };

export type HostedReplicationStatusPayload = { enabled: boolean, overall_status: OverallReplicationStatusPayload, practices: Array<PracticeReplicationStatusPayload>, alerts: Array<ReplicationAlertPayload>, };

export type TaskPriorityPayload = "fyi" | "important" | "urgent";

export type TaskStatePayload = "open" | "snoozed" | "completed" | "cancelled";

export type TaskEntityKindPayload = "patient" | "appointment" | "claim" | "treatment_plan" | "lab_case" | "web_submission" | "none";

export type TaskActionPayload = "assign" | "snooze" | "reopen" | "complete" | "cancel";

export type CreateStaffTaskRequest = { idempotency_key: string, office_id: string, patient_id: string | null, entity_kind: TaskEntityKindPayload | null, entity_id: string | null, title: string, notes: string | null, priority: TaskPriorityPayload | null, assigned_user_id: string | null, assigned_role_id: string | null, due_on: string | null, };

export type AssignStaffTaskRequest = { idempotency_key: string, assigned_user_id: string | null, assigned_role_id: string | null, };

export type SnoozeStaffTaskRequest = { idempotency_key: string, snoozed_until: string, note: string | null, };

export type ReopenStaffTaskRequest = { idempotency_key: string, note: string | null, };

export type CompleteStaffTaskRequest = { idempotency_key: string, completion_note: string | null, };

export type CancelStaffTaskRequest = { idempotency_key: string, reason: string, };

export type StaffTaskPayload = { id: string, practice_id: string, office_id: string, patient_id: string | null, patient_name: string | null, entity_kind: TaskEntityKindPayload, entity_id: string | null, title: string, notes: string | null, priority: TaskPriorityPayload, status: TaskStatePayload, actionable: boolean, overdue: boolean, assigned_user_id: string | null, assigned_user_name: string | null, assigned_role_id: string | null, assigned_role_name: string | null, due_on: string | null, snoozed_until: string | null, created_by: string, created_by_name: string, created_at: string, completed_by: string | null, completed_by_name: string | null, completed_at: string | null, completion_note: string | null, allowed_actions: Array<TaskActionPayload>, };

export type StaffTaskEventPayload = { id: string, position: number, event_type: string, occurred_at: string, user_id: string, user_name: string, assigned_user_id: string | null, assigned_user_name: string | null, assigned_role_id: string | null, assigned_role_name: string | null, snoozed_until: string | null, note: string | null, };

export type StaffTaskDetailPayload = { task: StaffTaskPayload, events: Array<StaffTaskEventPayload>, };

export type ExceptionKindPayload = "unconfirmed_visits" | "unacknowledged_medical_alerts" | "overdue_lab_cases" | "eligibility_reverification" | "unsigned_clinical_notes" | "aged_or_denied_claims" | "overdue_payment_plans" | "integration_sync_failures" | "overdue_staff_tasks";

export type ExceptionSeverityPayload = "fyi" | "important" | "urgent";

export type ThresholdDirectionPayload = "lookahead" | "aging";

export type ExceptionTargetKindPayload = "appointment" | "lab_case" | "note" | "claim" | "payment_plan" | "integration" | "staff_task";

export type ExceptionActionPayload = "confirm_visit" | "open_schedule" | "open_chart" | "sign_note" | "open_patient" | "verify_coverage" | "open_claims" | "open_ledger" | "open_integrations" | "open_tasks" | "complete_task";

export type ExceptionThresholdPayload = { kind: ExceptionKindPayload, direction: ThresholdDirectionPayload, fyi_threshold: number, important_threshold: number, urgent_threshold: number, };

export type ExceptionThresholdUpdateRequest = { kind: ExceptionKindPayload, fyi_threshold: number, important_threshold: number, urgent_threshold: number, };

export type SetExceptionThresholdsRequest = { idempotency_key: string, thresholds: Array<ExceptionThresholdUpdateRequest>, };

export type ExceptionItemPayload = { kind: ExceptionKindPayload, severity: ExceptionSeverityPayload, summary: string, target_kind: ExceptionTargetKindPayload, target_id: string, office_id: string | null, patient_id: string | null, patient_name: string | null, chart_id: string | null, age_days: number, count: number, allowed_actions: Array<ExceptionActionPayload>, };

export type DailyExceptionsFeedPayload = { thresholds: Array<ExceptionThresholdPayload>, urgent_count: number, important_count: number, fyi_count: number, items: Array<ExceptionItemPayload>, };

export type SortDirPayload = "asc" | "desc";

export type PredicateOpPayload = "eq" | "contains" | "gte" | "lte";

export type ColumnPredicatePayload = { column: string, op: PredicateOpPayload, value: string, };

export type SavedWorklistFiltersPayload = { period: string | null, from: string | null, to: string | null, office_id: string | null, provider_id: string | null, carrier_id: string | null, appointment_type_id: string | null, weekday: string | null, patient_id: string | null, user_id: string | null, procedure_code_id: string | null, min_days: number | null, group_by: string | null, predicates: Array<ColumnPredicatePayload>, };

export type SavedWorklistPayload = { id: string, name: string, source_report: string, source_title: string, filters: SavedWorklistFiltersPayload, columns: Array<string>, sort_column: string | null, sort_dir: SortDirPayload, shared: boolean, created_by: string, created_by_name: string, created_at: string, updated_at: string, retired: boolean, };

export type CreateSavedWorklistRequest = { idempotency_key: string, name: string, source_report: string, filters: SavedWorklistFiltersPayload, columns: Array<string>, sort_column: string | null, sort_dir: SortDirPayload, shared: boolean, };

export type UpdateSavedWorklistRequest = { idempotency_key: string, name: string, filters: SavedWorklistFiltersPayload, columns: Array<string>, sort_column: string | null, sort_dir: SortDirPayload, shared: boolean, };

export type RetireSavedWorklistRequest = { idempotency_key: string, };

export type WorklistBatchTargetPayload = { "kind": "saved", worklist_id: string, } | { "kind": "built_in", report_name: string, filters: SavedWorklistFiltersPayload, };

export type BatchContactPurposePayload = "recall" | "treatment" | "reactivation";

export type BatchContactOutcomePayload = "will_call" | "left_message" | "no_answer" | "declined" | "booked";

export type BatchMessageChannelPayload = "sms" | "email" | "phone";

export type BatchMessagePurposePayload = "appointment_reminders" | "recall" | "marketing";

export type BatchActionSpecPayload = { "kind": "record_outreach", purpose: BatchContactPurposePayload, outcome: BatchContactOutcomePayload, } | { "kind": "queue_message", channel: BatchMessageChannelPayload, purpose: BatchMessagePurposePayload, payload: string, } | { "kind": "create_staff_task", title: string, notes: string | null, priority: TaskPriorityPayload, assigned_user_id: string | null, assigned_role_id: string | null, due_on: string | null, office_id: string | null, };

export type BatchSkipReasonPayload = "missing_patient" | "duplicate_patient" | "deceased" | "outreach_stop" | "consent_revoked" | "no_consent" | "missing_contact_point" | "channel_preference";

export type BatchPreviewRowPayload = { row_key: string, patient_id: string | null, patient_name: string | null, office_id: string | null, summary: string, };

export type BatchSkippedRowPayload = { row_key: string, patient_id: string | null, patient_name: string | null, reason: BatchSkipReasonPayload, detail: string, };

export type WorklistBatchPreviewPayload = { source_title: string, action_kind: string, preview_hash: string, max_batch_size: number, exceeds_cap: boolean, total_matched: number, eligible_count: number, skipped_outreach_stop: number, skipped_consent: number, skipped_missing_contact: number, skipped_other: number, eligible: Array<BatchPreviewRowPayload>, skipped: Array<BatchSkippedRowPayload>, };

export type WorklistBatchResultPayload = { batch_run_id: string, action_kind: string, preview_hash: string, succeeded: number, skipped_consent: number, skipped_outreach_stop: number, skipped_missing_contact: number, skipped_other: number, failed: number, created_ids: Array<string>, skipped: Array<BatchSkippedRowPayload>, };

export type WorklistBatchPolicyPayload = { max_batch_size: number, };

export type PreviewWorklistBatchRequest = { target: WorklistBatchTargetPayload, action: BatchActionSpecPayload, };

export type ExecuteWorklistBatchRequest = { idempotency_key: string, target: WorklistBatchTargetPayload, action: BatchActionSpecPayload, preview_hash: string, };

export type SetWorklistBatchPolicyRequest = { idempotency_key: string, max_batch_size: number, };

export type GlobalAutomationStatusPayload = { global_paused: boolean, paused_reason: string | null, paused_by: string | null, paused_at: string | null, };

export type WorkflowRuleVersionPayload = { id: string, rule_id: string, version_number: number, trigger_kind: string, trigger_json: string, criteria_json: string, actions_json: string, authored_by: string, approved_by: string | null, created_at: string, };

export type WorkflowRulePayload = { id: string, office_id: string | null, slug: string, name: string, description: string | null, status: string, current_version_number: number, active_version_number: number | null, debounce_seconds: number, max_recursion_depth: number, created_by: string, created_at: string, updated_at: string, allowed_actions: Array<string>, current_version: WorkflowRuleVersionPayload | null, };

export type WorkflowRulesOverviewPayload = { global_status: GlobalAutomationStatusPayload, rules: Array<WorkflowRulePayload>, };

export type WorkflowStepPayload = { id: string, step_index: number, action_kind: string, status: string, attempts: number, max_attempts: number, delay_until: string | null, input_json: string, output_json: string, error_message: string | null, executed_command_id: string | null, updated_at: string, };

export type WorkflowRunPayload = { id: string, rule_id: string, rule_name: string, rule_version_id: string, office_id: string | null, patient_id: string | null, trigger_event_id: string | null, trigger_cursor: number | null, dedupe_key: string, recursion_depth: number, status: string, trace_json: string, error_message: string | null, next_resume_at: string | null, started_at: string, finished_at: string | null, allowed_actions: Array<string>, steps: Array<WorkflowStepPayload>, };

export type WorkflowApprovalPayload = { id: string, run_id: string, step_id: string, rule_id: string, rule_name: string, office_id: string | null, patient_id: string | null, proposed_action: string, proposed_payload_json: string, summary: string, status: string, requested_at: string, decided_by: string | null, decided_at: string | null, decision_note: string | null, allowed_actions: Array<string>, };

export type WorkflowAlertPayload = { id: string, rule_id: string, run_id: string, office_id: string | null, patient_id: string | null, appointment_id: string | null, severity: string, title: string, body: string, status: string, created_at: string, acknowledged_by: string | null, acknowledged_at: string | null, acknowledgment_note: string | null, allowed_actions: Array<string>, };

export type RulePackImportPreviewPayload = { schema_valid: boolean, valid_rule_count: number, warnings: Array<string>, conflicts: Array<string>, missing_dependencies: Array<string>, };

export type RulePackImportResultPayload = { imported_rule_ids: Array<string>, warnings: Array<string>, conflicts: Array<string>, missing_dependencies: Array<string>, };

export type OfficeBillingConfigPayload = { office_id: string, office_name: string, billing_npi: string | null, tax_id: string | null, default_fee_schedule_id: string | null, require_inter_office_travel_minutes: number | null, };

export type SetOfficeBillingConfigRequest = { idempotency_key: string, billing_npi: string | null, tax_id: string | null, default_fee_schedule_id: string | null, require_inter_office_travel_minutes: number | null, };

export type PlanOfficeFeeSchedulePayload = { insurance_plan_id: string, office_id: string, allowed_fee_schedule_id: string, };

export type SetPlanOfficeFeeScheduleRequest = { idempotency_key: string, insurance_plan_id: string, office_id: string, allowed_fee_schedule_id: string | null, };

export type OutboundMessagingStatusPayload = { paused: boolean, reason: string | null, paused_at: string | null, paused_by: string | null, dedup_window_minutes: number, pending_count: number, };

export type SetOutboundMessagingPauseRequest = { idempotency_key: string, paused: boolean, reason: string | null, dedup_window_minutes: number | null, };
