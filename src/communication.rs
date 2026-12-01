use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::commands::{
    self, Change, CommandError, CommandRequest, PatientSight, ReadOutcome, ReadTarget, Reader,
    authorize_read,
};
use crate::dates::{SqlDate, SqlInstant, date_text, instant_text, parse_date, parse_instant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time;
use crate::messaging::{self, ConsentStatus, MessagingChannel, MessagingError, MessagingPurpose};
use crate::outreach::OutreachReason;
use crate::patients::{PersonError, display_name};
use crate::permissions::{Access, Permission};

const SET_COMMUNICATION_PREFERENCE: &str = "set_communication_preference";
const SET_MARKETING_OPT_OUT: &str = "set_marketing_opt_out";
const SEND_MARKETING_MESSAGE: &str = "send_marketing_message";
const MARKETING_CAMPAIGN_RECIPIENTS: &str = "marketing_campaign_recipients";
const APPOINTMENT_REMINDER_TARGET: &str = "appointment_reminder_target";
const PATIENT_TABLE: &str = "patient";
const APPOINTMENT_TABLE: &str = "appointment";
const PREFERRED_CHANNEL_FIELD: &str = "preferred_channel";
const ALLOW_VOICEMAIL_FIELD: &str = "allow_voicemail";
const MARKETING_OPTED_OUT_FIELD: &str = "marketing_opted_out";
const ACTIVE_STATE: &str = "active";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW_SCHEDULE: Access = Access {
    permission: Permission::ScheduleView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommunicationChannel {
    Text,
    Phone,
    Email,
    Mail,
}

impl CommunicationChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            CommunicationChannel::Text => "text",
            CommunicationChannel::Phone => "phone",
            CommunicationChannel::Email => "email",
            CommunicationChannel::Mail => "mail",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CommunicationChannel::Text => "Text",
            CommunicationChannel::Phone => "Phone",
            CommunicationChannel::Email => "Email",
            CommunicationChannel::Mail => "Mail",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "text" => Some(CommunicationChannel::Text),
            "phone" => Some(CommunicationChannel::Phone),
            "email" => Some(CommunicationChannel::Email),
            "mail" => Some(CommunicationChannel::Mail),
            _ => None,
        }
    }

    pub(crate) fn to_messaging_channel(self) -> Option<MessagingChannel> {
        match self {
            CommunicationChannel::Text => Some(MessagingChannel::Sms),
            CommunicationChannel::Phone => Some(MessagingChannel::Phone),
            CommunicationChannel::Email => Some(MessagingChannel::Email),
            CommunicationChannel::Mail => None,
        }
    }
}

impl ToSql for CommunicationChannel {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for CommunicationChannel {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommunicationPreferenceInput {
    pub preferred_channel: CommunicationChannel,
    pub allow_voicemail: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommunicationPreference {
    pub preferred_channel: CommunicationChannel,
    pub allow_voicemail: bool,
    pub captured_on: NaiveDate,
}

impl CommunicationPreference {
    pub fn delivery_rule(self) -> &'static str {
        match (self.preferred_channel, self.allow_voicemail) {
            (CommunicationChannel::Text, false) => "Text only · no voicemail",
            (CommunicationChannel::Text, true) => "Text only",
            (CommunicationChannel::Phone, false) => "Phone · no voicemail",
            (CommunicationChannel::Phone, true) => "Phone",
            (CommunicationChannel::Email, false) => "Email · no voicemail",
            (CommunicationChannel::Email, true) => "Email",
            (CommunicationChannel::Mail, false) => "Mail · no voicemail",
            (CommunicationChannel::Mail, true) => "Mail",
        }
    }

    pub fn check_delivery(
        self,
        channel: CommunicationChannel,
        voicemail: bool,
    ) -> Result<(), PersonError> {
        if voicemail && !self.allow_voicemail {
            return Err(PersonError::VoicemailNotAllowed);
        }
        if self.preferred_channel != channel {
            return Err(PersonError::ChannelNotPermitted {
                preferred: self.preferred_channel,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketingConsent {
    pub opted_out: bool,
    pub occurred_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignRecipient {
    pub patient_id: String,
    pub patient_name: String,
    pub due_date: NaiveDate,
    pub channel: Option<CommunicationChannel>,
    pub allow_voicemail: bool,
    pub delivery_rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderTarget {
    pub appointment_id: String,
    pub patient_id: String,
    pub channel: Option<CommunicationChannel>,
    pub allow_voicemail: bool,
    pub captured_on: Option<NaiveDate>,
    pub delivery_rule: Option<String>,
    pub marketing_opted_out: bool,
}

impl ReminderTarget {
    pub fn check_delivery(
        &self,
        channel: CommunicationChannel,
        voicemail: bool,
    ) -> Result<(), PersonError> {
        if voicemail && !self.allow_voicemail {
            return Err(PersonError::VoicemailNotAllowed);
        }
        if let Some(preferred) = self.channel
            && preferred != channel
        {
            return Err(PersonError::ChannelNotPermitted { preferred });
        }
        Ok(())
    }
}

struct ActiveSubject {
    person_id: String,
    name: String,
    home_office_id: String,
    stop: Option<OutreachReason>,
    deceased_on: Option<NaiveDate>,
}

fn active_subject(db: &Db, patient_id: &str) -> Result<ActiveSubject, PersonError> {
    let (subject, state) = db
        .conn()
        .query_row(
            "SELECT patient.person_id, person.first_name, person.last_name, \
                    patient.home_office_id, patient.outreach_stop, person.deceased_on, \
                    patient.record_state \
             FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok((
                    ActiveSubject {
                        person_id: row.get(0)?,
                        name: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
                        home_office_id: row.get(3)?,
                        stop: row.get(4)?,
                        deceased_on: row.get::<_, Option<SqlDate>>(5)?.map(|date| date.0),
                    },
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(PersonError::UnknownPatient)?;
    if state == ACTIVE_STATE {
        Ok(subject)
    } else {
        Err(PersonError::PatientNotActive)
    }
}

fn bool_flag(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn encode_preference(pref: CommunicationPreference) -> String {
    format!(
        "{}|{}|{}",
        pref.preferred_channel.as_str(),
        bool_flag(pref.allow_voicemail),
        date_text(pref.captured_on)
    )
}

fn decode_preference(text: &str) -> Result<CommunicationPreference, CommandError> {
    let mut parts = text.split('|');
    let channel = parts
        .next()
        .and_then(CommunicationChannel::parse)
        .ok_or(CommandError::Database(rusqlite::Error::InvalidQuery))?;
    let allow_voicemail = match parts.next() {
        Some("1") => true,
        Some("0") => false,
        _ => return Err(CommandError::Database(rusqlite::Error::InvalidQuery)),
    };
    let captured_on = parts
        .next()
        .and_then(parse_date)
        .ok_or(CommandError::Database(rusqlite::Error::InvalidQuery))?;
    Ok(CommunicationPreference {
        preferred_channel: channel,
        allow_voicemail,
        captured_on,
    })
}

fn encode_consent(consent: MarketingConsent) -> String {
    format!(
        "{}|{}",
        bool_flag(consent.opted_out),
        instant_text(consent.occurred_at)
    )
}

fn decode_consent(text: &str) -> Result<MarketingConsent, CommandError> {
    let mut parts = text.split('|');
    let opted_out = match parts.next() {
        Some("1") => true,
        Some("0") => false,
        _ => return Err(CommandError::Database(rusqlite::Error::InvalidQuery)),
    };
    let occurred_at = parts
        .next()
        .and_then(parse_instant)
        .ok_or(CommandError::Database(rusqlite::Error::InvalidQuery))?;
    Ok(MarketingConsent {
        opted_out,
        occurred_at,
    })
}

pub fn set_communication_preference(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    input: CommunicationPreferenceInput,
) -> Result<CommunicationPreference, CommandError> {
    let encoded = commands::run_refusable(
        db,
        SET_COMMUNICATION_PREFERENCE,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| write_preference(db, request, patient_id, input, command_id),
    )?;
    decode_preference(&encoded)
}

fn write_preference(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    input: CommunicationPreferenceInput,
    command_id: &str,
) -> Result<String, CommandError> {
    let subject = active_subject(db, patient_id)?;
    let prior = preference_of(db, patient_id)?;
    let captured_on = local_time::local_today(db, &subject.home_office_id)?;
    let updated_at = db.now_utc();
    db.conn().execute(
        "INSERT INTO patient_communication_preference \
         (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (patient_id) DO UPDATE SET \
           preferred_channel = excluded.preferred_channel, \
           allow_voicemail = excluded.allow_voicemail, \
           captured_on = excluded.captured_on, \
           captured_by = excluded.captured_by, \
           updated_at = excluded.updated_at, \
           command_id = excluded.command_id",
        params![
            patient_id,
            input.preferred_channel,
            i64::from(input.allow_voicemail),
            SqlDate(captured_on),
            request.user_id,
            SqlInstant(updated_at),
            command_id
        ],
    )?;
    let mut changes = Vec::new();
    let prior_channel = prior.map(|row| row.preferred_channel.as_str());
    if prior_channel != Some(input.preferred_channel.as_str()) {
        changes.push(Change::of(
            PREFERRED_CHANNEL_FIELD,
            prior_channel,
            Some(input.preferred_channel.as_str()),
        ));
    }
    let prior_vm = prior.map(|row| bool_flag(row.allow_voicemail));
    let next_vm = bool_flag(input.allow_voicemail);
    if prior_vm != Some(next_vm) {
        changes.push(Change::of(ALLOW_VOICEMAIL_FIELD, prior_vm, Some(next_vm)));
    }
    if !changes.is_empty() {
        commands::record_changes(db, command_id, &changes)?;
    }
    commands::audit_success(
        db,
        request,
        SET_COMMUNICATION_PREFERENCE,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(encode_preference(CommunicationPreference {
        preferred_channel: input.preferred_channel,
        allow_voicemail: input.allow_voicemail,
        captured_on,
    }))
}

pub fn set_marketing_opt_out(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    opted_out: bool,
) -> Result<MarketingConsent, CommandError> {
    let encoded = commands::run_refusable(
        db,
        SET_MARKETING_OPT_OUT,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| write_marketing_opt_out(db, request, patient_id, opted_out, command_id),
    )?;
    decode_consent(&encoded)
}

fn write_marketing_opt_out(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    opted_out: bool,
    command_id: &str,
) -> Result<String, CommandError> {
    let _subject = active_subject(db, patient_id)?;
    let prior = marketing_consent_of(db, patient_id)?.map(|row| bool_flag(row.opted_out));
    let occurred_at = db.now_utc();
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO patient_marketing_consent_event \
         (id, position, patient_id, opted_out, occurred_at, recorded_by, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM patient_marketing_consent_event), ?2, ?3, ?4, ?5, ?6)",
        params![
            id,
            patient_id,
            i64::from(opted_out),
            SqlInstant(occurred_at),
            request.user_id,
            command_id
        ],
    )?;
    let next_flag = bool_flag(opted_out);
    if prior != Some(next_flag) {
        commands::record_changes(
            db,
            command_id,
            &[Change::of(
                MARKETING_OPTED_OUT_FIELD,
                prior,
                Some(next_flag),
            )],
        )?;
    }
    commands::audit_success(
        db,
        request,
        SET_MARKETING_OPT_OUT,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(encode_consent(MarketingConsent {
        opted_out,
        occurred_at,
    }))
}

pub fn send_marketing_message(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    channel: CommunicationChannel,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SEND_MARKETING_MESSAGE,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| write_marketing_message(db, request, patient_id, channel, command_id),
    )
}

fn write_marketing_message(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    channel: CommunicationChannel,
    command_id: &str,
) -> Result<String, CommandError> {
    let subject = active_subject(db, patient_id)?;
    if let Some(deceased_on) = subject.deceased_on {
        return Err(PersonError::PersonDeceased { deceased_on }.into());
    }
    let legacy_consent = marketing_consent_of(db, patient_id)?;
    if let Some(consent) = legacy_consent.filter(|row| row.opted_out) {
        let opted_out_on =
            local_time::local_date_at(db, &subject.home_office_id, consent.occurred_at)?;
        return Err(PersonError::MarketingOptedOut { opted_out_on }.into());
    }
    if let Some(msg_channel) = channel.to_messaging_channel() {
        match messaging::latest_consent(
            db,
            &subject.person_id,
            msg_channel,
            MessagingPurpose::Marketing,
        )? {
            Some((ConsentStatus::Revoked, revoked_at)) => {
                return Err(MessagingError::ConsentRevoked {
                    channel: msg_channel,
                    purpose: MessagingPurpose::Marketing,
                    revoked_at,
                }
                .into());
            }
            None if legacy_consent.is_none() => {
                return Err(MessagingError::NoConsent {
                    channel: msg_channel,
                    purpose: MessagingPurpose::Marketing,
                }
                .into());
            }
            Some((ConsentStatus::Granted, _)) | None => {}
        }
    }
    if let Some(reason) = subject.stop {
        return Err(PersonError::OutreachStopped {
            name: subject.name,
            reason,
        }
        .into());
    }
    if let Some(pref) = preference_of(db, patient_id)?
        && pref.preferred_channel != channel
    {
        return Err(PersonError::ChannelNotPermitted {
            preferred: pref.preferred_channel,
        }
        .into());
    }
    let id = new_ulid(db)?;
    commands::audit_success(
        db,
        request,
        SEND_MARKETING_MESSAGE,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(id)
}

pub fn marketing_campaign_recipients(
    db: &Db,
    reader: &Reader,
    channel: Option<CommunicationChannel>,
) -> Result<Vec<CampaignRecipient>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        MARKETING_CAMPAIGN_RECIPIENTS,
        VIEW_SCHEDULE,
        ReadTarget::Query,
        |db, held| campaign_rows(db, reader, held, channel),
    )
}

fn campaign_rows(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    channel: Option<CommunicationChannel>,
) -> Result<Vec<CampaignRecipient>, CommandError> {
    let due = lists::due_rows(db, held)?;
    let mut recipients = Vec::new();
    for entry in due {
        if is_marketing_opted_out(db, &entry.patient_id)? {
            continue;
        }
        let pref = preference_of(db, &entry.patient_id)?;
        if let (Some(requested), Some(stored)) = (channel, pref)
            && stored.preferred_channel != requested
        {
            continue;
        }
        if is_marketing_consent_revoked(
            db,
            &entry.patient_id,
            channel,
            pref.map(|row| row.preferred_channel),
        )? {
            continue;
        }
        commands::audit_read_once(
            db,
            reader.user_id,
            MARKETING_CAMPAIGN_RECIPIENTS,
            PATIENT_TABLE,
            &entry.patient_id,
            &entry.patient_id,
        )?;
        recipients.push(CampaignRecipient {
            patient_id: entry.patient_id,
            patient_name: entry.patient_name,
            due_date: entry.due_date,
            channel: pref.map(|row| row.preferred_channel),
            allow_voicemail: pref.is_none_or(|row| row.allow_voicemail),
            delivery_rule: pref.map(|row| row.delivery_rule().to_string()),
        });
    }
    Ok(recipients)
}

pub fn appointment_reminder_target(
    db: &Db,
    reader: &Reader,
    appointment_id: &str,
) -> Result<Option<ReminderTarget>, CommandError> {
    let target = ReadTarget::ChartRow {
        table: APPOINTMENT_TABLE,
        id: appointment_id,
    };
    authorize_read(
        db,
        reader,
        APPOINTMENT_REMINDER_TARGET,
        VIEW_SCHEDULE,
        target,
    )?;
    db.in_transaction(|db| {
        let found: Option<(String, String, Option<NaiveDate>)> = db
            .conn()
            .query_row(
                "SELECT appointment.office_id, chart.patient_id, person.deceased_on \
                 FROM appointment \
                 JOIN chart ON chart.id = appointment.chart_id \
                 JOIN patient ON patient.id = chart.patient_id \
                 JOIN person ON person.id = patient.person_id \
                 WHERE appointment.id = ?1",
                [appointment_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get::<_, Option<SqlDate>>(2)?.map(|date| date.0),
                    ))
                },
            )
            .optional()?;
        let Some((office_id, patient_id, deceased_on)) = found else {
            return Ok(None);
        };
        if deceased_on.is_some() {
            return Ok(None);
        }
        let held = PatientSight::of(db, reader.user_id, &patient_id)?
            .offices(db, Permission::ScheduleView)?;
        if !held.contains(&office_id) {
            return Ok(None);
        }
        let pref = preference_of(db, &patient_id)?;
        let opted_out = is_marketing_opted_out(db, &patient_id)?;
        commands::audit_read(
            db,
            reader.user_id,
            APPOINTMENT_REMINDER_TARGET,
            APPOINTMENT_TABLE,
            appointment_id,
            Some(&patient_id),
            ReadOutcome::Success,
        )?;
        Ok::<_, CommandError>(Some(ReminderTarget {
            appointment_id: appointment_id.to_string(),
            patient_id,
            channel: pref.map(|row| row.preferred_channel),
            allow_voicemail: pref.is_none_or(|row| row.allow_voicemail),
            captured_on: pref.map(|row| row.captured_on),
            delivery_rule: pref.map(|row| row.delivery_rule().to_string()),
            marketing_opted_out: opted_out,
        }))
    })
}

pub(crate) fn preference_of(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Option<CommunicationPreference>> {
    db.conn()
        .query_row(
            "SELECT preferred_channel, allow_voicemail, captured_on \
             FROM patient_communication_preference WHERE patient_id = ?1",
            [patient_id],
            |row| {
                Ok(CommunicationPreference {
                    preferred_channel: row.get(0)?,
                    allow_voicemail: row.get::<_, i64>(1)? == 1,
                    captured_on: row.get::<_, SqlDate>(2)?.0,
                })
            },
        )
        .optional()
}

pub(crate) fn marketing_consent_of(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Option<MarketingConsent>> {
    let patients = crate::patient_merge::merged_patient_ids_expr("patient_id");
    db.conn()
        .query_row(
            &format!(
                "SELECT opted_out, occurred_at \
                 FROM patient_marketing_consent_event \
                 WHERE {patients} \
                 ORDER BY position DESC LIMIT 1"
            ),
            [patient_id],
            |row| {
                Ok(MarketingConsent {
                    opted_out: row.get::<_, i64>(0)? == 1,
                    occurred_at: row.get::<_, SqlInstant>(1)?.0,
                })
            },
        )
        .optional()
}

pub(crate) fn is_marketing_opted_out(db: &Db, patient_id: &str) -> rusqlite::Result<bool> {
    Ok(marketing_consent_of(db, patient_id)?.is_some_and(|row| row.opted_out))
}

fn is_marketing_consent_revoked(
    db: &Db,
    patient_id: &str,
    requested: Option<CommunicationChannel>,
    preferred: Option<CommunicationChannel>,
) -> rusqlite::Result<bool> {
    let Some(person_id): Option<String> = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?
    else {
        return Ok(false);
    };
    if let Some(target) = requested.or(preferred) {
        let Some(mc) = target.to_messaging_channel() else {
            return Ok(false);
        };
        return Ok(matches!(
            messaging::latest_consent(db, &person_id, mc, MessagingPurpose::Marketing)?,
            Some((ConsentStatus::Revoked, _))
        ));
    }
    let mut any_revoked = false;
    for mc in [
        MessagingChannel::Sms,
        MessagingChannel::Email,
        MessagingChannel::Phone,
    ] {
        match messaging::latest_consent(db, &person_id, mc, MessagingPurpose::Marketing)? {
            Some((ConsentStatus::Granted, _)) => return Ok(false),
            Some((ConsentStatus::Revoked, _)) => any_revoked = true,
            None => {}
        }
    }
    Ok(any_revoked)
}
