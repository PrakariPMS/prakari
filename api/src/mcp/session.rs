use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use prakari::ids::fill_random_bytes;
use serde_json::{Value, json};

pub const MCP_SESSION_ID_HEADER: &str = "mcp-session-id";
pub const DEFAULT_OVERRIDE_DURATION_MINUTES: u64 = 30;
pub const MAX_OVERRIDE_DURATION_MINUTES: u64 = 60;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(4 * 60 * 60);
const MAX_SESSIONS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhiDisclosureMode {
    #[default]
    Sanitized,
    FirstLastInitial,
    Full,
}

impl PhiDisclosureMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "sanitized" => Some(Self::Sanitized),
            "first_last_initial" => Some(Self::FirstLastInitial),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sanitized => "sanitized",
            Self::FirstLastInitial => "first_last_initial",
            Self::Full => "full",
        }
    }

    pub fn is_sanitized(self) -> bool {
        !matches!(self, Self::Full)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpSessionError {
    SessionRequired,
    SessionNotFound,
    ClientMismatch,
}

#[derive(Debug, Clone)]
struct McpSessionEntry {
    api_client_id: String,
    mode: PhiDisclosureMode,
    override_reason: Option<String>,
    override_expires_at: Option<Instant>,
    last_seen_at: Instant,
}

#[derive(Debug, Clone)]
pub struct McpSessionUpdate {
    pub session_id: String,
    pub mode: PhiDisclosureMode,
    pub reason: Option<String>,
    pub expires_in_seconds: Option<u64>,
}

#[derive(Clone, Default)]
pub struct McpSessionStore {
    inner: Arc<Mutex<HashMap<String, McpSessionEntry>>>,
}

impl McpSessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_session(&self, api_client_id: &str) -> String {
        let now = Instant::now();
        let mut raw = [0_u8; 24];
        fill_random_bytes(&mut raw).expect("os csprng");
        let mut session_id = String::with_capacity(5 + raw.len() * 2);
        session_id.push_str("mcps_");
        for byte in raw {
            let _ = write!(&mut session_id, "{byte:02x}");
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        prune_expired(&mut guard, now);
        if guard.len() >= MAX_SESSIONS
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen_at)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            session_id.clone(),
            McpSessionEntry {
                api_client_id: api_client_id.to_string(),
                mode: PhiDisclosureMode::Sanitized,
                override_reason: None,
                override_expires_at: None,
                last_seen_at: now,
            },
        );
        session_id
    }

    pub fn get_mode(
        &self,
        session_id: &str,
        api_client_id: &str,
    ) -> Result<PhiDisclosureMode, McpSessionError> {
        let now = Instant::now();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = active_entry_mut(&mut guard, session_id, api_client_id, now)?;
        if let Some(expires_at) = entry.override_expires_at
            && now >= expires_at
        {
            entry.mode = PhiDisclosureMode::Sanitized;
            entry.override_reason = None;
            entry.override_expires_at = None;
        }
        Ok(entry.mode)
    }

    pub fn set_mode(
        &self,
        session_id: &str,
        api_client_id: &str,
        mode: PhiDisclosureMode,
        reason: Option<String>,
        duration_minutes: u64,
    ) -> Result<McpSessionUpdate, McpSessionError> {
        let now = Instant::now();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = active_entry_mut(&mut guard, session_id, api_client_id, now)?;
        entry.mode = mode;
        if mode == PhiDisclosureMode::Sanitized {
            entry.override_reason = None;
            entry.override_expires_at = None;
            Ok(McpSessionUpdate {
                session_id: session_id.to_string(),
                mode,
                reason: None,
                expires_in_seconds: None,
            })
        } else {
            let clamped = duration_minutes.clamp(1, MAX_OVERRIDE_DURATION_MINUTES);
            let secs = clamped * 60;
            entry.override_reason = reason.clone();
            entry.override_expires_at = Some(now + Duration::from_secs(secs));
            Ok(McpSessionUpdate {
                session_id: session_id.to_string(),
                mode,
                reason,
                expires_in_seconds: Some(secs),
            })
        }
    }

    pub fn delete_session(
        &self,
        session_id: &str,
        api_client_id: &str,
    ) -> Result<bool, McpSessionError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.get(session_id) {
            None => Ok(false),
            Some(entry) if entry.api_client_id != api_client_id => {
                Err(McpSessionError::ClientMismatch)
            }
            Some(_) => {
                guard.remove(session_id);
                Ok(true)
            }
        }
    }

    #[doc(hidden)]
    pub fn expire_override_now(&self, session_id: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(session_id)
            && entry.override_expires_at.is_some()
        {
            entry.override_expires_at = Some(Instant::now() - Duration::from_secs(1));
        }
    }
}

fn active_entry_mut<'a>(
    guard: &'a mut HashMap<String, McpSessionEntry>,
    session_id: &str,
    api_client_id: &str,
    now: Instant,
) -> Result<&'a mut McpSessionEntry, McpSessionError> {
    let expired = match guard.get(session_id) {
        None => return Err(McpSessionError::SessionNotFound),
        Some(entry) => now.saturating_duration_since(entry.last_seen_at) > SESSION_IDLE_TTL,
    };
    if expired {
        guard.remove(session_id);
        return Err(McpSessionError::SessionNotFound);
    }
    let entry = guard
        .get_mut(session_id)
        .expect("entry existence verified above");
    if entry.api_client_id != api_client_id {
        return Err(McpSessionError::ClientMismatch);
    }
    entry.last_seen_at = now;
    Ok(entry)
}

fn prune_expired(map: &mut HashMap<String, McpSessionEntry>, now: Instant) {
    map.retain(|_, entry| now.saturating_duration_since(entry.last_seen_at) <= SESSION_IDLE_TTL);
}

#[derive(Clone)]
pub struct McpSessionContext {
    pub store: McpSessionStore,
    pub session_id: Option<String>,
    pub mode: PhiDisclosureMode,
}

impl McpSessionContext {
    pub fn stateless() -> Self {
        Self {
            store: McpSessionStore::new(),
            session_id: None,
            mode: PhiDisclosureMode::Sanitized,
        }
    }
}

fn first_alpha_upper(token: &str) -> Option<char> {
    token
        .chars()
        .find(|c| c.is_alphabetic())
        .and_then(|c| c.to_uppercase().next())
}

fn is_name_suffix(token: &str) -> bool {
    let cleaned = token.trim_matches(|c: char| !c.is_alphanumeric());
    matches!(
        cleaned.to_ascii_lowercase().as_str(),
        "jr" | "sr" | "ii" | "iii" | "iv" | "v"
    )
}

fn strip_nickname_delimiters(token: &str) -> &str {
    token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ','))
}

fn is_nickname_token(token: &str) -> bool {
    (token.starts_with('"') && token.ends_with('"'))
        || (token.starts_with('(') && token.ends_with(')'))
        || (token.starts_with('\'') && token.ends_with('\''))
}

pub fn format_name_for_mode(raw: &str, mode: PhiDisclosureMode) -> String {
    if mode == PhiDisclosureMode::Full {
        return raw.to_string();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (first_opt, last_opt): (Option<&str>, Option<&str>) =
        if let Some((last_raw, first_raw)) = trimmed.split_once(',') {
            let first_tokens: Vec<&str> = first_raw
                .split_whitespace()
                .filter(|t| !is_nickname_token(t))
                .map(strip_nickname_delimiters)
                .filter(|t| first_alpha_upper(t).is_some())
                .collect();
            let last_tokens: Vec<&str> = last_raw
                .split_whitespace()
                .map(strip_nickname_delimiters)
                .filter(|t| first_alpha_upper(t).is_some())
                .collect();
            let last = last_tokens
                .iter()
                .rev()
                .find(|t| !is_name_suffix(t))
                .copied()
                .or_else(|| last_tokens.last().copied());
            (first_tokens.first().copied(), last)
        } else {
            let tokens: Vec<&str> = trimmed
                .split_whitespace()
                .filter(|t| !is_nickname_token(t))
                .map(strip_nickname_delimiters)
                .filter(|t| first_alpha_upper(t).is_some())
                .collect();
            if tokens.len() <= 1 {
                (tokens.first().copied(), None)
            } else {
                let first = tokens.first().copied();
                let last = tokens[1..]
                    .iter()
                    .rev()
                    .find(|t| !is_name_suffix(t))
                    .copied()
                    .or_else(|| tokens.last().copied());
                (first, last)
            }
        };

    match (first_opt, last_opt) {
        (Some(first), Some(last)) => {
            let fi = first_alpha_upper(first).unwrap_or('?');
            let li = first_alpha_upper(last).unwrap_or('?');
            match mode {
                PhiDisclosureMode::Sanitized => format!("{fi}. {li}."),
                PhiDisclosureMode::FirstLastInitial => format!("{first} {li}."),
                PhiDisclosureMode::Full => raw.to_string(),
            }
        }
        (Some(only), None) | (None, Some(only)) => {
            let initial = first_alpha_upper(only).unwrap_or('?');
            match mode {
                PhiDisclosureMode::Sanitized => format!("{initial}."),
                PhiDisclosureMode::FirstLastInitial => only.to_string(),
                PhiDisclosureMode::Full => raw.to_string(),
            }
        }
        (None, None) => String::new(),
    }
}

pub fn mask_identifier(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 4 {
        "****".to_string()
    } else {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("****{tail}")
    }
}

pub fn mask_birth_date(raw: &str, mode: PhiDisclosureMode) -> String {
    if mode == PhiDisclosureMode::Full {
        return raw.to_string();
    }
    let trimmed = raw.trim();
    if trimmed.len() >= 4 && trimmed.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        trimmed[..4].to_string()
    } else {
        "****".to_string()
    }
}

pub fn mask_chart_number(raw: &str, mode: PhiDisclosureMode) -> String {
    if mode == PhiDisclosureMode::Full {
        return raw.to_string();
    }
    mask_identifier(raw)
}

pub fn attach_phi_metadata(payload: &mut Value, mode: PhiDisclosureMode) {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("phi_disclosure_mode".to_string(), json!(mode.as_str()));
        obj.insert("phi_sanitized".to_string(), json!(mode.is_sanitized()));
    }
}

/// Applies fail-closed PHI sanitization for `mode` and attaches
/// `phi_disclosure_mode` / `phi_sanitized` metadata to the payload root.
pub fn finalize_phi_payload(payload: &mut Value, mode: PhiDisclosureMode) {
    sanitize_phi_value(payload, mode);
    attach_phi_metadata(payload, mode);
}

fn initial_or_empty(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else if let Some(ch) = first_alpha_upper(trimmed) {
        format!("{ch}.")
    } else {
        "****".to_string()
    }
}

/// Transforms known scalar PHI keys in-place according to `mode`.
/// Returns `Some(true)` to retain the key (`Null` or transformed string),
/// `Some(false)` to drop it fail-closed (unexpected non-string/non-null JSON type),
/// or `None` if `key` is not a transformed-PHI scalar key.
fn transform_phi_scalar(key: &str, val: &mut Value, mode: PhiDisclosureMode) -> Option<bool> {
    let keep_string_or_null =
        |val: &mut Value, transform: fn(&str, PhiDisclosureMode) -> String| match val {
            Value::Null => true,
            Value::String(text) => {
                *text = transform(text, mode);
                true
            }
            _ => false,
        };
    match key {
        "patient_name"
        | "display_name"
        | "preferred_name"
        | "legal_name"
        | "responsible_party_name" => Some(keep_string_or_null(val, format_name_for_mode)),
        "first_name" => Some(keep_string_or_null(val, |text, mode| {
            if mode == PhiDisclosureMode::Sanitized {
                initial_or_empty(text)
            } else {
                text.to_string()
            }
        })),
        "last_name" => Some(keep_string_or_null(val, |text, _| initial_or_empty(text))),
        "birth_date" | "dob" | "date_of_birth" => Some(keep_string_or_null(val, mask_birth_date)),
        "chart_number" => Some(keep_string_or_null(val, mask_chart_number)),
        "member_id" | "ssn" | "responsible_person_id" => {
            Some(keep_string_or_null(val, |text, _| mask_identifier(text)))
        }
        _ => None,
    }
}

/// Non-PHI keys unconditionally permitted in sanitized MCP tool payloads
/// (`PhiDisclosureMode::Sanitized` and `PhiDisclosureMode::FirstLastInitial`).
///
/// Any key not listed here, not handled by [`transform_phi_scalar`], and not
/// admitted by [`is_context_allowed_key`] is **omitted fail-closed** when
/// `mode != PhiDisclosureMode::Full`.
///
/// Keep this allowlist strictly limited to opaque IDs, structural containers,
/// disclosure flags, clinical/billing codes & statuses, aggregate counts,
/// integer-cent/basis-point metrics, dates/timestamps, and non-patient staff,
/// office, carrier, or lab metadata. Never add free-text patient narratives,
/// contact fields, or clinical note bodies here.
fn is_allowlisted_non_phi_key(key: &str) -> bool {
    matches!(
        key,
        // Opaque IDs & references
        "id" | "patient_id"
            | "person_id"
            | "chart_id"
            | "office_id"
            | "home_office_id"
            | "appointment_id"
            | "claim_id"
            | "coverage_id"
            | "plan_item_id"
            | "version_id"
            | "provider_id"
            | "operatory_id"
            | "lab_case_id"
            | "appointment_type_id"
            | "procedure_id"
            | "receipt_id"
            | "entry_id"
            | "task_id"
            | "target_id"
            | "entity_id"
        // PHI / disclosure metadata & withholding flags
            | "phi_disclosure_mode"
            | "phi_sanitized"
            | "phi_redacted"
            | "identifiers_masked"
            | "visit_withheld"
            | "next_visit_withheld"
            | "visit_date_withheld"
            | "withheld_sections"
            | "notes_withheld_by_phi_mode"
            | "truncated"
        // Statuses, enums, codes, categories & clinical/billing structure
            | "status"
            | "kind"
            | "stream"
            | "code"
            | "severity"
            | "stage"
            | "grade"
            | "phase"
            | "priority"
            | "confirmation"
            | "standing"
            | "source"
            | "finding_type"
            | "target"
            | "target_kind"
            | "entity_kind"
            | "queue"
            | "appointment_status"
            | "cancel_reason"
            | "allowed_actions"
            | "procedure_codes"
            | "flags"
            | "alerts"
            | "lists"
            | "basis"
            | "basis_kind"
            | "basis_assumptions"
            | "estimate_basis"
            | "max_note"
            | "label"
            | "title"
            | "report"
            | "key"
            | "drill"
            | "totals_drill"
            | "term"
            | "entry_state"
            | "tender"
            | "payer"
            | "carrier"
            | "carrier_name"
            | "plan"
            | "plan_name"
            | "material"
            | "tooth"
            | "surfaces"
            | "region"
            | "region_kind"
            | "coverage"
            | "drug_name"
            | "strength"
            | "directions"
            | "quantity"
            | "refills"
            | "sex"
            | "language"
            | "interpreter_needed"
            | "patient_confirmed"
            | "bookable"
            | "asap"
            | "medical_alert"
            | "verify_coverage"
            | "overdue"
            | "expired"
            | "is_emergency"
            | "is_try_in"
            | "actionable"
            | "timezone"
            | "office_name"
            | "operatory"
            | "provider"
            | "provider_name"
            | "prescriber_name"
            | "referring_provider_name"
            | "recipient_name"
            | "recipient_specialty"
            | "recipient_practice_name"
            | "lab_name"
            | "user_name"
            | "recorded_by"
            | "assigned_user_name"
            | "assigned_role_name"
            | "resource_name"
            | "appointment_type_name"
            | "appointment_type"
        // Counts, durations, metrics & money (_cents, _bp, _count, _minutes)
            | "fee_cents"
            | "allowed_cents"
            | "held_write_off_cents"
            | "balance_cents"
            | "patient_due_cents"
            | "insurance_pending_cents"
            | "write_off_pending_cents"
            | "insurance_estimate_cents"
            | "write_off_estimate_cents"
            | "writeoff_cents"
            | "insurer_cents"
            | "patient_cents"
            | "approved_cents"
            | "patient_portion_cents"
            | "amount_cents"
            | "entry_total_cents"
            | "total_cents"
            | "paid_cents"
            | "credit_cents"
            | "applicable_credit_cents"
            | "total_patient_balance_cents"
            | "scheduled_production_cents"
            | "daily_production_goal_cents"
            | "cancelled_production_cents"
            | "completed_production_cents"
            | "scheduled_cents"
            | "goal_cents"
            | "utilization_pct_bp"
            | "open_plan_items"
            | "conditions_count"
            | "missing_forms_count"
            | "site_count"
            | "sites_assessed"
            | "sites_eligible"
            | "worst_depth_mm"
            | "bleeding_pct_tenths"
            | "scheduled_count"
            | "confirmed_count"
            | "unconfirmed_count"
            | "asap_count"
            | "medical_alert_count"
            | "verify_coverage_count"
            | "lab_ready_count"
            | "lab_overdue_count"
            | "low_reliability_count"
            | "completed_count"
            | "cancelled_count"
            | "no_show_count"
            | "appointment_count"
            | "booked_minutes"
            | "available_minutes"
            | "open_minutes"
            | "needed_minutes"
            | "effective_misses"
            | "months_overdue"
            | "interval_months"
            | "age_days"
            | "fyi"
            | "important"
            | "urgent"
            | "total"
            | "total_count"
            | "total_row_count"
            | "row_count"
            | "item_count"
            | "pending_offers_count"
            | "active_count"
            | "position"
        // Dates, date buckets & timestamps
            | "date"
            | "from"
            | "to"
            | "submitted_at"
            | "calculated_at"
            | "starts_local"
            | "ends_local"
            | "opens_local"
            | "closes_local"
            | "delivery_starts_local"
            | "last_trigger_date"
            | "due_date"
            | "due_on"
            | "target_on"
            | "exam_on"
            | "recorded_on"
            | "recorded_at"
            | "sent_on"
            | "scheduled_on"
            | "completed_on"
            | "written_on"
            | "expires_on"
            | "appeal_due_on"
            | "visit_date"
            | "observed_on"
            | "occurred_on"
            | "started_on"
            | "snoozed_until"
            | "created_at"
            | "added_at"
        // Structural containers (arrays / nested objects whose children are recursively allowlisted)
            | "claims"
            | "problems"
            | "refusal"
            | "schedule"
            | "today_visit"
            | "next_visit"
            | "recall"
            | "money"
            | "chart"
            | "coverages"
            | "conditions"
            | "phases"
            | "items"
            | "latest_perio_exam"
            | "lab_cases"
            | "outgoing_referrals"
            | "predeterminations"
            | "identity"
            | "provider_of_record"
            | "totals"
            | "lines"
            | "yesterday"
            | "provider_summaries"
            | "highlights"
            | "sections"
            | "medical_history"
            | "allergy_status"
            | "last_review"
            | "allergies"
            | "medications"
            | "risk_flags"
            | "vitals"
            | "premed_taken_today"
            | "perio"
            | "procedures"
            | "entries"
            | "prescriptions"
            | "referrals"
            | "candidates"
            | "columns"
            | "rows"
            | "cells"
            | "counts"
            | "period"
            | "filters"
            | "definitions"
            | "findings"
            | "open_hours"
            | "operatories"
            | "utilization"
            | "production"
            | "blockouts"
            | "appointments"
            | "providers"
            | "lab"
            | "patients"
            | "pending_claims"
            | "uncharged_procedures"
            | "payment_plan"
            | "installments"
            | "recent_rows"
            | "insurance_estimate_basis"
            | "tasks"
    )
}

/// Keys whose names are generic enough to risk leaking free-text PHI if allowed
/// globally, so they are permitted only inside their designated non-PHI container
/// or when holding a non-string structural wrapper.
fn is_context_allowed_key(parent_key: Option<&str>, key: &str, val: &Value) -> bool {
    match key {
        // Clinical/resource/filter names — never a top-level or patient `name`.
        "name" => matches!(
            parent_key,
            Some(
                "conditions"
                    | "allergies"
                    | "medications"
                    | "risk_flags"
                    | "vitals"
                    | "provider_of_record"
                    | "operatories"
                    | "appointment_type"
                    | "filters"
            )
        ),
        // Structured `sections.notes` metadata wrapper or `null` — never a free-text string.
        "notes" => matches!(val, Value::Object(_) | Value::Null),
        // Medical-history entry detail only.
        "detail" => matches!(
            parent_key,
            Some("allergies" | "medications" | "risk_flags" | "vitals")
        ),
        // Claim scrub diagnostic or static notes-withheld notice only.
        "message" => matches!(parent_key, Some("problems" | "notes")),
        // Referral clinical reason or ledger adjustment/reversal reason only.
        "reason" => matches!(parent_key, Some("referrals" | "recent_rows")),
        // Ledger totals object, or pre-sanitized daily-exception item summary.
        "summary" => val.is_object() || (val.is_string() && parent_key == Some("items")),
        // Estimate basis explanation string only.
        "note" => parent_key == Some("insurance_estimate_basis"),
        // Report glossary definition text only.
        "text" => parent_key == Some("definitions"),
        // Report filter value only.
        "value" => parent_key == Some("filters"),
        _ => false,
    }
}

/// Recursively sanitizes `value` using a **fail-closed key allowlist** when
/// `mode != PhiDisclosureMode::Full`.
///
/// - Known scalar PHI keys (patient names, birth dates, chart numbers, member
///   IDs, SSNs, responsible person IDs) are transformed according to `mode`
///   (or dropped if their JSON value is neither a string nor `null`).
/// - Explicitly allowlisted non-PHI keys (and context-scoped keys inside their
///   designated non-PHI containers) are retained and recursively sanitized.
/// - Any unrecognized key is **omitted by default** so newly added fields can
///   never leak PHI through sanitized MCP responses.
pub fn sanitize_phi_value(value: &mut Value, mode: PhiDisclosureMode) {
    if mode == PhiDisclosureMode::Full {
        return;
    }
    sanitize_phi_value_in_context(value, mode, None);
}

fn sanitize_phi_value_in_context(
    value: &mut Value,
    mode: PhiDisclosureMode,
    parent_key: Option<&str>,
) {
    match value {
        Value::Object(map) => {
            map.retain(|key, val| {
                if let Some(keep) = transform_phi_scalar(key.as_str(), val, mode) {
                    return keep;
                }
                if is_allowlisted_non_phi_key(key.as_str())
                    || is_context_allowed_key(parent_key, key.as_str(), val)
                {
                    sanitize_phi_value_in_context(val, mode, Some(key.as_str()));
                    true
                } else {
                    false
                }
            });
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_phi_value_in_context(item, mode, parent_key);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sanitize_phi_value_omits_unknown_and_unlisted_fields_fail_closed() {
        let original = json!({
            "patient_id": "01PATIENT00000000000000001",
            "display_name": "Marisol Vega",
            "birth_date": "1985-04-12",
            "chart_number": "CH-009876",
            "member_id": "MEM-12345678",
            "balance_cents": 12500,
            "status": "active",
            // Unlisted PHI-bearing keys that MUST NOT leak in sanitized modes:
            "guardian_full_name": "Carlos Vega",
            "chart_narrative": "Patient reports sharp pain on tooth 14",
            "emergency_contact_phone": "555-0199",
            "ssn_last4": "4321",
            "ssn_numeric": 4321,
            "body": "Clinical free-text note body",
            "notes": "Patient called about balance",
            "name": "Marisol Vega",
            "phone": "555-0100",
            "email": "marisol@example.com",
            "address": "123 Main St",
            "emergency_contact": {
                "patient_name": "Carlos Vega",
                "phone": "555-0199"
            },
            "chart": {
                "chart_id": "01CHART0000000000000000001",
                "conditions": [
                    {
                        "name": "Hypertension",
                        "recorded_on": "2026-01-10",
                        "chart_narrative": "Nested unlisted narrative"
                    }
                ],
                "identity": {
                    "preferred_name": "Mari",
                    "sex": "female",
                    "language": "en",
                    "interpreter_needed": false,
                    "maiden_name": "Morales",
                    "provider_of_record": {
                        "id": "01PROV00000000000000000001",
                        "name": "Dr. Elena Vance",
                        "personal_cell": "555-0188"
                    }
                }
            },
            "sections": {
                "notes": {
                    "total_count": 2,
                    "notes_withheld_by_phi_mode": true,
                    "message": "Free-text clinical note bodies are withheld.",
                    "body": "Should never leak inside notes section"
                }
            }
        });

        // 1. Default Sanitized mode: fail-closed on every unlisted field
        let mut sanitized = original.clone();
        sanitize_phi_value(&mut sanitized, PhiDisclosureMode::Sanitized);

        for forbidden_key in [
            "guardian_full_name",
            "chart_narrative",
            "emergency_contact_phone",
            "ssn_last4",
            "ssn_numeric",
            "body",
            "notes",
            "name",
            "phone",
            "email",
            "address",
            "emergency_contact",
        ] {
            assert!(
                sanitized.get(forbidden_key).is_none(),
                "Sanitized mode leaked unlisted top-level key '{forbidden_key}': {sanitized}"
            );
        }
        assert!(
            sanitized["chart"]["conditions"][0]
                .get("chart_narrative")
                .is_none()
        );
        assert!(sanitized["chart"]["identity"].get("maiden_name").is_none());
        assert!(
            sanitized["chart"]["identity"]["provider_of_record"]
                .get("personal_cell")
                .is_none()
        );
        assert!(sanitized["sections"]["notes"].get("body").is_none());

        // Legitimate non-PHI keys and transformed PHI keys remain intact
        assert_eq!(sanitized["patient_id"], json!("01PATIENT00000000000000001"));
        assert_eq!(sanitized["display_name"], json!("M. V."));
        assert_eq!(sanitized["birth_date"], json!("1985"));
        assert_eq!(sanitized["chart_number"], json!("****9876"));
        assert_eq!(sanitized["member_id"], json!("****5678"));
        assert_eq!(sanitized["balance_cents"], json!(12500));
        assert_eq!(sanitized["status"], json!("active"));
        assert_eq!(
            sanitized["chart"]["conditions"][0]["name"],
            json!("Hypertension")
        );
        assert_eq!(
            sanitized["chart"]["identity"]["preferred_name"],
            json!("M.")
        );
        assert_eq!(
            sanitized["chart"]["identity"]["provider_of_record"]["name"],
            json!("Dr. Elena Vance")
        );
        assert_eq!(sanitized["sections"]["notes"]["total_count"], json!(2));
        assert_eq!(
            sanitized["sections"]["notes"]["notes_withheld_by_phi_mode"],
            json!(true)
        );
        assert_eq!(
            sanitized["sections"]["notes"]["message"],
            json!("Free-text clinical note bodies are withheld.")
        );

        // 2. FirstLastInitial mode: still fail-closed on every unlisted field
        let mut fli = original.clone();
        sanitize_phi_value(&mut fli, PhiDisclosureMode::FirstLastInitial);
        assert!(fli.get("guardian_full_name").is_none());
        assert!(fli.get("chart_narrative").is_none());
        assert!(fli.get("emergency_contact_phone").is_none());
        assert!(fli.get("ssn_last4").is_none());
        assert!(fli.get("body").is_none());
        assert!(fli.get("notes").is_none());
        assert_eq!(fli["display_name"], json!("Marisol V."));
        assert_eq!(fli["birth_date"], json!("1985"));
        assert_eq!(fli["chart_number"], json!("****9876"));

        // 3. Full mode: leaves payload unmodified
        let mut full = original.clone();
        sanitize_phi_value(&mut full, PhiDisclosureMode::Full);
        assert_eq!(full, original);
    }

    #[test]
    fn sanitize_phi_value_handles_edge_cases_idempotently_and_fails_closed_on_wrong_types() {
        let mut payload = json!({
            "display_name": "Marisol Vega",
            "first_name": "Marisol",
            "last_name": "Vega",
            "birth_date": "1985-04-12",
            "chart_number": "CH-009876",
            "member_id": "****123456789",
            "patient_name": { "nested": "Marisol Vega" },
            "dob": 19850412,
            "preferred_name": null,
            "message": "Top-level free text message must be dropped",
            "detail": "Top-level detail must be dropped",
            "reason": "Top-level reason must be dropped",
            "text": "Top-level text must be dropped",
            "note": "Top-level note must be dropped",
            "summary": "Top-level summary string must be dropped",
            "problems": [
                { "code": "missing_tooth", "severity": "error", "message": "Missing tooth number." }
            ]
        });

        sanitize_phi_value(&mut payload, PhiDisclosureMode::Sanitized);
        assert_eq!(payload["display_name"], json!("M. V."));
        assert_eq!(payload["first_name"], json!("M."));
        assert_eq!(payload["last_name"], json!("V."));
        assert_eq!(payload["birth_date"], json!("1985"));
        assert_eq!(payload["chart_number"], json!("****9876"));
        assert_eq!(payload["member_id"], json!("****6789"));
        assert!(payload.get("patient_name").is_none());
        assert!(payload.get("dob").is_none());
        assert_eq!(payload["preferred_name"], Value::Null);
        assert!(payload.get("message").is_none());
        assert!(payload.get("detail").is_none());
        assert!(payload.get("reason").is_none());
        assert!(payload.get("text").is_none());
        assert!(payload.get("note").is_none());
        assert!(payload.get("summary").is_none());
        assert_eq!(
            payload["problems"][0]["message"],
            json!("Missing tooth number.")
        );

        // Idempotent under repeated sanitization
        let once = payload.clone();
        sanitize_phi_value(&mut payload, PhiDisclosureMode::Sanitized);
        assert_eq!(payload, once);
    }
}
