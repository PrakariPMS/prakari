use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::communication::{self, CommunicationPreferenceInput};
use prakari::dates::{date_text, parse_date};
use prakari::local_time::ZoneError;
use prakari::messaging::MessagingError;
use prakari::outreach::{self, ContactPurpose};
use prakari::patients::{
    self, NewPerson, PatientMergeError, PatientRecordRefusal, PeopleTextQuery, PersonDetails,
    PersonError, RecallPlan,
};
use prakari::referral_sources::{self, ReferralSourceInput};
use prakari::registration::{self, NewRegistration, Registrant, RegistrationError};
use prakari::schedule::{self};
use prakari::users;
use serde::Deserialize;

use super::booking::booking_failure;
use super::documents::document_refusal;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, OfficeQuery, Params,
    StrictJson, map_common_command_error, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    CampaignRecipientPayload, CommunicationChannelPayload, CommunicationPreferencePayload,
    MarketingConsentPayload, MarketingMessageSentPayload, OutreachStopSetPayload,
    RecallContactRecordedPayload, RecordRecallContactRequest, ReminderTargetPayload,
    SendMarketingMessageRequest, SetCommunicationPreferenceRequest, SetMarketingConsentRequest,
    SetOutreachStopRequest,
};
use crate::payload::{
    CreatePersonRequest, CreatedPersonPayload, PatientReferralSetPayload, PersonHitPayload,
    ReferralSourcePayload, ReferralSourceSetPayload, RegisterPatientRequest,
    RegisteredPatientPayload, RegistrationPayload, SetPatientReferralRequest,
    SetReferralSourceRequest,
};
use crate::payload::{
    MergePatientsRequest, PatientMergePreviewPayload, PatientMergeResultPayload, PatientPayload,
    PeopleMatchPayload, PreviewPatientMergeRequest,
};
use crate::payload::{
    OfficeProviderPayload, PersonDetailsSetPayload, ProviderOfRecordSetPayload,
    RecallPlanSetPayload, SetPersonDetailsRequest, SetProviderOfRecordRequest,
    SetRecallPlanRequest, SetTreatmentFollowUpOwnerRequest, StaffPayload,
    TreatmentFollowUpOwnerSetPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/people", get(search_people).post(post_person))
        .query_route("/persons", get(search_persons))
        .route("/staff", get(read_staff))
        .route(
            "/referral-sources",
            get(read_referral_sources).post(post_referral_source),
        )
        .route("/patients", post(post_patient))
        .route("/patients/merge/preview", post(post_patient_merge_preview))
        .route("/patients/merge", post(post_patient_merge))
        .route("/patients/{patient_id}", get(read_patient))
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
        .query_route(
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
        .query_route("/providers", get(list_office_providers))
        .route(
            "/patients/{patient_id}/registration",
            get(read_registration),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeopleSearchQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

fn people_query_text(text: Option<&str>) -> Result<String, ApiError> {
    let text = text.unwrap_or("").trim();
    if text.is_empty() {
        Err(ApiError::InvalidQuery)
    } else {
        Ok(text.to_string())
    }
}

fn people_limit(requested: Option<u32>) -> Result<u32, ApiError> {
    match requested {
        Some(0) => Err(ApiError::InvalidQuery),
        other => Ok(patients::people_search_limit(other)),
    }
}

fn people_search_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Unexpected, ApiError::internal)
}

async fn search_people(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<PeopleSearchQuery>,
) -> Result<Json<Vec<PeopleMatchPayload>>, ApiError> {
    let text = people_query_text(query.q.as_deref())?;
    let limit = people_limit(query.limit)?;
    let matches = app
        .run_read(caller, move |db, reader| {
            patients::search_matching_people(db, reader, &PeopleTextQuery { text: &text, limit })
                .map(|matches| {
                    matches
                        .into_iter()
                        .map(PeopleMatchPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(people_search_failure)
        })
        .await?;
    Ok(Json(matches))
}

async fn read_patient(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<PatientPayload>, ApiError> {
    let patient = app
        .run_read(caller, move |db, reader| {
            patients::patient_by_id(db, reader, &patient_id).map_err(people_search_failure)
        })
        .await?;
    patient
        .map(|patient| Json(PatientPayload::from(patient)))
        .ok_or(ApiError::NotFound)
}

fn patient_merge_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::PatientMerge(failure) => patient_merge_refusal(failure),
        other => ApiError::internal(other),
    })
}

fn patient_merge_refusal(failure: PatientMergeError) -> ApiError {
    match failure {
        PatientMergeError::ReasonRequired => refusal(
            "reason_required",
            "Enter a reason for merging these patients.",
        ),
        PatientMergeError::UnknownPatient => ApiError::NotFound,
        PatientMergeError::Lifecycle(PatientRecordRefusal::CannotMergeIntoSelf) => refusal(
            "cannot_merge_into_self",
            "Pick two different patients to merge.",
        ),
        PatientMergeError::Lifecycle(PatientRecordRefusal::SourceAlreadyMerged) => refusal(
            "source_already_merged",
            "The source patient has already been merged.",
        ),
        PatientMergeError::Lifecycle(PatientRecordRefusal::SourceNotActive) => refusal(
            "source_not_active",
            "The source patient record is not active.",
        ),
        PatientMergeError::Lifecycle(PatientRecordRefusal::TargetAlreadyMerged) => refusal(
            "target_already_merged",
            "The target patient has already been merged.",
        ),
        PatientMergeError::Lifecycle(PatientRecordRefusal::TargetNotActive) => refusal(
            "target_not_active",
            "The target patient record is not active.",
        ),
        PatientMergeError::OverlappingAppointments => refusal(
            "overlapping_appointments",
            "Both patients have overlapping upcoming appointments. Reschedule or cancel one before merging.",
        ),
        PatientMergeError::FutureLabCaseAppointment => refusal(
            "future_lab_case_appointment",
            "The source patient has an upcoming appointment linked to a lab case. Complete or unlink it before merging.",
        ),
        PatientMergeError::Zone(zone) => zone_failure(zone),
        PatientMergeError::Database(error) => ApiError::internal(error),
    }
}

async fn post_patient_merge_preview(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<PreviewPatientMergeRequest>,
) -> Result<Json<PatientMergePreviewPayload>, ApiError> {
    let preview = app
        .run_read(caller, move |db, reader| {
            patients::preview_patient_merge(
                db,
                reader,
                &body.source_patient_id,
                &body.target_patient_id,
            )
            .map(PatientMergePreviewPayload::from)
            .map_err(patient_merge_failure)
        })
        .await?;
    Ok(Json(preview))
}

async fn post_patient_merge(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<MergePatientsRequest>,
) -> Result<Json<PatientMergeResultPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let merged = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            patients::merge_patients(
                db,
                request,
                &body.source_patient_id,
                &body.target_patient_id,
                &body.reason,
            )
            .map(PatientMergeResultPayload::from)
            .map_err(patient_merge_failure)
        })
        .await?;
    Ok(Json(merged))
}

pub(super) fn registration_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Registration(failure) => registration_refusal(failure),
        other => ApiError::internal(other),
    })
}

pub(super) fn registration_refusal(failure: RegistrationError) -> ApiError {
    match failure {
        RegistrationError::DuplicateCandidates(candidates) => {
            ApiError::duplicate_patient(candidates.into_iter().map(Into::into).collect())
        }
        RegistrationError::GuardianRequired => {
            refusal("guardian_required", "Under 18 needs a guardian.")
        }
        RegistrationError::OverrideReasonRequired => refusal(
            "override_reason_required",
            "A reason is required to register anyway.",
        ),
        RegistrationError::SelfSubscriberMustBeThePatient => refusal(
            "self_subscriber_must_be_the_patient",
            "Only the patient can be a subscriber of relationship self.",
        ),
        RegistrationError::CoverageOverlaps => refusal(
            "coverage_overlaps",
            "That coverage overlaps another row of the same order.",
        ),
        RegistrationError::CannotDemotePrimary => refusal(
            "cannot_demote_primary",
            "Only a new primary coverage can move the current primary to secondary.",
        ),
        RegistrationError::NoPrimaryToDemote => refusal(
            "no_primary_to_demote",
            "There is no active primary coverage on that date to move to secondary.",
        ),
        RegistrationError::ReferralSourceNameRequired => {
            refusal("referral_source_name_required", "Name the referral source.")
        }
        RegistrationError::ReferralSourceNameTaken => refusal(
            "referral_source_name_taken",
            "A referral source with that name already exists.",
        ),
        RegistrationError::ReferralSourceUnknown => refusal(
            "referral_source_unknown",
            "That referral source is not on this practice's list.",
        ),
        RegistrationError::ReferralSourceRetired => refusal(
            "referral_source_retired",
            "That referral source is retired. Pick another.",
        ),
        RegistrationError::ReferralNoteNeedsSource => refusal(
            "referral_note_needs_source",
            "Pick a source before adding a note.",
        ),
        RegistrationError::ReferringProviderUnknown => refusal(
            "referring_provider_unknown",
            "That referring provider is not on file.",
        ),
        RegistrationError::ReferringProviderRetired => refusal(
            "referring_provider_retired",
            "That referring provider is retired.",
        ),
        RegistrationError::ReferringProviderWrongDirection => refusal(
            "referring_provider_wrong_direction",
            "That provider is not configured for incoming referrals.",
        ),
        RegistrationError::ReferringProviderSourceMismatch => refusal(
            "referring_provider_source_mismatch",
            "The referral source does not match the chosen referring provider.",
        ),
        RegistrationError::AlreadyAPatient => {
            refusal("already_a_patient", "This person is already a patient.")
        }
        RegistrationError::UnsupportedCardMediaType => refusal(
            "unsupported_card_media_type",
            "Choose a PNG, JPEG, WebP, or PDF file for the insurance card.",
        ),
        RegistrationError::UnknownCoverageCard => ApiError::NotFound,
        RegistrationError::Document(failure) => document_refusal(failure),
        RegistrationError::BirthDateRequired => ApiError::InvalidDate,
        RegistrationError::UnknownPerson
        | RegistrationError::UnknownPatient
        | RegistrationError::UnknownPlan
        | RegistrationError::Zone(ZoneError::UnknownOffice | ZoneError::UnknownPractice) => {
            ApiError::NotFound
        }
        other => ApiError::internal(other),
    }
}

async fn post_patient(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<RegisterPatientRequest>,
) -> Result<(StatusCode, Json<RegisteredPatientPayload>), ApiError> {
    let key = body.idempotency_key.clone();
    let registered = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let registrant = match (&body.person, &body.person_id) {
                (Some(person), None) => Registrant::New(NewPerson {
                    first_name: &person.first_name,
                    last_name: &person.last_name,
                    birth_date: Some(parse_date(&person.birth_date).ok_or(ApiError::InvalidDate)?),
                    mobile_phone: person.mobile_phone.as_deref(),
                    email: person.email.as_deref(),
                }),
                (None, Some(person_id)) => Registrant::Existing(person_id),
                _ => return Err(ApiError::MalformedBody),
            };
            let registration = NewRegistration {
                registrant,
                home_office_id: &body.home_office_id,
                responsible_person_id: body.responsible_person_id.as_deref(),
                duplicate_override: body.duplicate_override.as_deref(),
                referral_source_id: body.referral_source_id.as_deref(),
                referral_note: body.referral_note.as_deref(),
                referring_provider_id: body.referring_provider_id.as_deref(),
                incoming_referral_reason: body.incoming_referral_reason.as_deref(),
            };
            registration::register_patient(db, request, &registration)
                .map(RegisteredPatientPayload::from)
                .map_err(registration_failure)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(registered)))
}

async fn post_person(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<CreatePersonRequest>,
) -> Result<Json<CreatedPersonPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let birth_date = body
        .birth_date
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let key = body.idempotency_key.clone();
    let created = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let person = NewPerson {
                first_name: &body.first_name,
                last_name: &body.last_name,
                birth_date,
                mobile_phone: body.mobile_phone.as_deref(),
                email: body.email.as_deref(),
            };
            patients::create_person(db, request, &person)
                .map(|person_id| CreatedPersonPayload { person_id })
                .map_err(registration_failure)
        })
        .await?;
    Ok(Json(created))
}

fn person_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Person(failure) => person_refusal(failure),
        CommandError::Messaging(failure) => messaging_refusal(failure),
        other => ApiError::internal(other),
    })
}

fn messaging_refusal(failure: MessagingError) -> ApiError {
    match failure {
        MessagingError::UnknownPerson => ApiError::NotFound,
        MessagingError::PersonNotActive => refusal(
            "person_not_active",
            "This person record was entered in error.",
        ),
        MessagingError::PersonDeceased { deceased_on } => outreach_refusal(
            "person_deceased",
            format!(
                "This person is recorded as deceased on {}.",
                date_text(deceased_on)
            ),
        ),
        MessagingError::NoConsent { .. } => refusal(
            "no_messaging_consent",
            "No messaging consent is on file for this channel and purpose.",
        ),
        MessagingError::ConsentRevoked { .. } => refusal(
            "messaging_consent_revoked",
            "Messaging consent was revoked for this channel and purpose.",
        ),
        MessagingError::MarketingOptedOut { opted_out_on } => outreach_refusal(
            "marketing_opted_out",
            format!(
                "This patient opted out of marketing messages on {}.",
                date_text(opted_out_on)
            ),
        ),
        MessagingError::OutreachStopped { reason } => outreach_refusal(
            "outreach_stopped",
            format!("Outreach is stopped: {}.", reason.label()),
        ),
        MessagingError::ChannelNotPermitted { preferred } => outreach_refusal(
            "channel_not_permitted",
            format!(
                "This patient requested {} only.",
                preferred.label().to_lowercase()
            ),
        ),
        MessagingError::EmptyPayload => refusal("empty_payload", "Enter a message payload."),
        MessagingError::DuplicateMessageSuppressed { window_minutes, .. } => outreach_refusal(
            "duplicate_message_suppressed",
            format!(
                "A duplicate message was already queued within the last {window_minutes} minutes."
            ),
        ),
        MessagingError::InvalidDedupWindow => refusal(
            "invalid_dedup_window",
            "Duplicate-send window must be between 0 and 10080 minutes.",
        ),
        MessagingError::Zone(_) | MessagingError::Database(_) => ApiError::internal(failure),
    }
}

fn outreach_refusal(code: &'static str, message: String) -> ApiError {
    ApiError::Refused {
        code,
        message,
        visit: None,
    }
}

fn person_refusal(failure: PersonError) -> ApiError {
    match failure {
        PersonError::UnknownPerson
        | PersonError::UnknownPatient
        | PersonError::UnknownContactPoint => ApiError::NotFound,
        PersonError::PersonNotActive => refusal(
            "person_not_active",
            "This person record was entered in error.",
        ),
        PersonError::DeceasedBeforeBirthDate => refusal(
            "deceased_before_birth_date",
            "Date of death cannot be before date of birth.",
        ),
        PersonError::PersonDeceased { deceased_on } => outreach_refusal(
            "person_deceased",
            format!(
                "This person is recorded as deceased on {}.",
                date_text(deceased_on)
            ),
        ),
        PersonError::ContactPointValueEmpty => {
            refusal("contact_point_value_empty", "Enter a contact value.")
        }
        PersonError::ContactPointRankInvalid => refusal(
            "contact_point_rank_invalid",
            "Contact rank must be at least 1.",
        ),
        PersonError::ContactPointEffectiveRangeInvalid => refusal(
            "contact_point_effective_range_invalid",
            "End date cannot be before start date.",
        ),
        PersonError::ContactPointAlreadyEnded => refusal(
            "contact_point_already_ended",
            "That contact point has already ended.",
        ),
        PersonError::LanguageCodeInvalid => refusal(
            "language_code_invalid",
            "Enter the language as a two- or three-letter ISO 639 code.",
        ),
        PersonError::InterpreterNeedsLanguage => refusal(
            "interpreter_needs_language",
            "Name the language before marking an interpreter needed.",
        ),
        PersonError::PatientNotActive => refusal(
            "patient_not_active",
            "This patient record was entered in error.",
        ),
        PersonError::ProviderNotInPractice => refusal(
            "provider_not_in_practice",
            "That provider is not in this practice.",
        ),
        PersonError::ProviderTerminated => refusal(
            "provider_terminated",
            "That provider has left the practice.",
        ),
        PersonError::FollowUpOwnerNotActive => refusal(
            "follow_up_owner_not_active",
            "That person is not an active staff member.",
        ),
        PersonError::RecallIntervalInvalid => refusal(
            "recall_interval_invalid",
            "Enter the recall interval as 1 to 60 months.",
        ),
        PersonError::VisitBooked { name } => outreach_refusal(
            "visit_booked",
            format!("{name} has a visit booked. Cancel it first."),
        ),
        PersonError::OutreachStopped { name, reason } => outreach_refusal(
            "outreach_stopped",
            format!(
                "Outreach to {name} is stopped: {}. Resume outreach first.",
                reason.label()
            ),
        ),
        PersonError::OutreachUnchanged {
            name,
            stopped: Some(reason),
        } => outreach_refusal(
            "outreach_unchanged",
            format!("Outreach to {name} is already stopped: {}.", reason.label()),
        ),
        PersonError::OutreachUnchanged {
            name,
            stopped: None,
        } => outreach_refusal(
            "outreach_unchanged",
            format!("Outreach to {name} is not stopped."),
        ),
        PersonError::MarketingOptedOut { opted_out_on } => outreach_refusal(
            "marketing_opted_out",
            format!(
                "This patient opted out of marketing messages on {}.",
                date_text(opted_out_on)
            ),
        ),
        PersonError::ChannelNotPermitted { preferred } => outreach_refusal(
            "channel_not_permitted",
            format!(
                "This patient requested {} only.",
                preferred.label().to_lowercase()
            ),
        ),
        PersonError::VoicemailNotAllowed => refusal(
            "voicemail_not_allowed",
            "This patient requested no voicemail.",
        ),
        PersonError::Database(failure) => ApiError::internal(failure),
    }
}

async fn post_person_details(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetPersonDetailsRequest>,
) -> Result<Json<PersonDetailsSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let details = PersonDetails {
                    patient_id: &patient_id,
                    preferred_name: body.preferred_name.as_deref(),
                    sex: body.sex.map(Into::into),
                    language: body.language.as_deref(),
                    interpreter_needed: body.interpreter_needed,
                };
                patients::set_person_details(db, request, &details)
                    .map(|person_id| PersonDetailsSetPayload { person_id })
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

async fn post_provider_of_record(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetProviderOfRecordRequest>,
) -> Result<Json<ProviderOfRecordSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                patients::set_provider_of_record(
                    db,
                    request,
                    &patient_id,
                    body.provider_id.as_deref(),
                )
                .map(|patient_id| ProviderOfRecordSetPayload { patient_id })
                .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

async fn read_staff(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<StaffPayload>>, ApiError> {
    let staff = app
        .run_read(caller, move |db, reader| {
            users::list_staff(db, reader)
                .map(|rows| rows.into_iter().map(StaffPayload::from).collect())
                .map_err(person_failure)
        })
        .await?;
    Ok(Json(staff))
}

async fn post_treatment_follow_up_owner(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetTreatmentFollowUpOwnerRequest>,
) -> Result<Json<TreatmentFollowUpOwnerSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                patients::set_treatment_follow_up_owner(
                    db,
                    request,
                    &patient_id,
                    body.user_id.as_deref(),
                )
                .map(|patient_id| TreatmentFollowUpOwnerSetPayload { patient_id })
                .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

async fn post_recall_plan(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetRecallPlanRequest>,
) -> Result<Json<RecallPlanSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let plan = RecallPlan {
                    patient_id: &patient_id,
                    interval_months: body.interval_months,
                    kind: body.kind.into(),
                    restart: body.restart,
                };
                patients::set_recall_plan(db, request, &plan)
                    .map(|patient_id| RecallPlanSetPayload { patient_id })
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

async fn post_outreach_stop(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetOutreachStopRequest>,
) -> Result<Json<OutreachStopSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                outreach::set_outreach_stop(db, request, &patient_id, body.reason.map(Into::into))
                    .map(|patient_id| OutreachStopSetPayload { patient_id })
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

async fn post_recall_contact(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<RecordRecallContactRequest>,
) -> Result<Json<RecallContactRecordedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let recorded = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let purpose = body.purpose.map_or(ContactPurpose::Recall, Into::into);
                outreach::record_recall_contact(
                    db,
                    request,
                    &patient_id,
                    purpose,
                    body.outcome.into(),
                )
                .map(|contact_id| RecallContactRecordedPayload { contact_id })
                .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(recorded))
}

async fn list_office_providers(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfficeQuery>,
) -> Result<Json<Vec<OfficeProviderPayload>>, ApiError> {
    let providers = app
        .run_read(caller, move |db, reader| {
            schedule::office_providers(db, reader, &query.office_id)
                .map(|providers| providers.into_iter().map(Into::into).collect())
                .map_err(|failure| match failure {
                    CommandError::Zone(failure) => zone_failure(failure),
                    other => booking_failure(db, reader, other),
                })
        })
        .await?;
    Ok(Json(providers))
}

async fn search_persons(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<PeopleSearchQuery>,
) -> Result<Json<Vec<PersonHitPayload>>, ApiError> {
    let text = people_query_text(query.q.as_deref())?;
    let limit = people_limit(query.limit)?;
    let hits = app
        .run_read(caller, move |db, reader| {
            patients::search_persons(db, reader, &PeopleTextQuery { text: &text, limit })
                .map(|hits| {
                    hits.into_iter()
                        .map(PersonHitPayload::from)
                        .collect::<Vec<_>>()
                })
                .map_err(registration_failure)
        })
        .await?;
    Ok(Json(hits))
}

async fn read_registration(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<RegistrationPayload>, ApiError> {
    let view = app
        .run_read(caller, move |db, reader| {
            registration::registration_view(db, reader, &patient_id).map_err(registration_failure)
        })
        .await?;
    view.map(|view| Json(RegistrationPayload::from(view)))
        .ok_or(ApiError::NotFound)
}

async fn read_referral_sources(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ReferralSourcePayload>>, ApiError> {
    let sources = app
        .run_read(caller, move |db, reader| {
            referral_sources::list_referral_sources(db, reader)
                .map(|rows| rows.into_iter().map(ReferralSourcePayload::from).collect())
                .map_err(registration_failure)
        })
        .await?;
    Ok(Json(sources))
}

async fn post_referral_source(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetReferralSourceRequest>,
) -> Result<Json<ReferralSourceSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let source = ReferralSourceInput {
                id: body.id.as_deref(),
                name: &body.name,
                retired: body.retired,
            };
            referral_sources::set_referral_source(db, request, &source)
                .map(|id| ReferralSourceSetPayload { id })
                .map_err(registration_failure)
        })
        .await?;
    Ok(Json(set))
}

async fn post_patient_referral(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetPatientReferralRequest>,
) -> Result<Json<PatientReferralSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                referral_sources::set_patient_referral(
                    db,
                    request,
                    &patient_id,
                    body.referral_source_id.as_deref(),
                    body.note.as_deref(),
                )
                .map(|patient_id| PatientReferralSetPayload { patient_id })
                .map_err(registration_failure)
            },
        )
        .await?;
    Ok(Json(set))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CampaignRecipientsQuery {
    #[serde(default)]
    channel: Option<CommunicationChannelPayload>,
}

async fn post_communication_preference(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetCommunicationPreferenceRequest>,
) -> Result<Json<CommunicationPreferencePayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let saved = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                let input = CommunicationPreferenceInput {
                    preferred_channel: body.preferred_channel.into(),
                    allow_voicemail: body.allow_voicemail,
                };
                communication::set_communication_preference(db, request, &patient_id, input)
                    .map(CommunicationPreferencePayload::from)
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(saved))
}

async fn post_marketing_consent(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SetMarketingConsentRequest>,
) -> Result<Json<MarketingConsentPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let saved = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                communication::set_marketing_opt_out(db, request, &patient_id, body.opted_out)
                    .map(MarketingConsentPayload::from)
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(saved))
}

async fn post_marketing_message(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    StrictJson(body): StrictJson<SendMarketingMessageRequest>,
) -> Result<Json<MarketingMessageSentPayload>, ApiError> {
    let channel = body.channel;
    let key = body.idempotency_key.clone();
    let sent = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&patient_id, &body)),
            move |db, request| {
                communication::send_marketing_message(db, request, &patient_id, channel.into())
                    .map(|message_id| MarketingMessageSentPayload {
                        message_id,
                        channel,
                    })
                    .map_err(person_failure)
            },
        )
        .await?;
    Ok(Json(sent))
}

async fn read_campaign_recipients(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<CampaignRecipientsQuery>,
) -> Result<Json<Vec<CampaignRecipientPayload>>, ApiError> {
    let recipients = app
        .run_read(caller, move |db, reader| {
            communication::marketing_campaign_recipients(db, reader, query.channel.map(Into::into))
                .map(|rows| {
                    rows.into_iter()
                        .map(CampaignRecipientPayload::from)
                        .collect()
                })
                .map_err(people_search_failure)
        })
        .await?;
    Ok(Json(recipients))
}

async fn read_reminder_target(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<ReminderTargetPayload>, ApiError> {
    let target = app
        .run_read(caller, move |db, reader| {
            communication::appointment_reminder_target(db, reader, &appointment_id)
                .map_err(people_search_failure)
        })
        .await?;
    target
        .map(|row| Json(ReminderTargetPayload::from(row)))
        .ok_or(ApiError::NotFound)
}
