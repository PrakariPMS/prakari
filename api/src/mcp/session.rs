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
        let Some(entry) = guard.get_mut(session_id) else {
            return Err(McpSessionError::SessionNotFound);
        };
        if now.saturating_duration_since(entry.last_seen_at) > SESSION_IDLE_TTL {
            guard.remove(session_id);
            return Err(McpSessionError::SessionNotFound);
        }
        if entry.api_client_id != api_client_id {
            return Err(McpSessionError::ClientMismatch);
        }
        entry.last_seen_at = now;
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
        let Some(entry) = guard.get_mut(session_id) else {
            return Err(McpSessionError::SessionNotFound);
        };
        if now.saturating_duration_since(entry.last_seen_at) > SESSION_IDLE_TTL {
            guard.remove(session_id);
            return Err(McpSessionError::SessionNotFound);
        }
        if entry.api_client_id != api_client_id {
            return Err(McpSessionError::ClientMismatch);
        }
        entry.last_seen_at = now;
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

pub fn sanitize_phi_value(value: &mut Value, mode: PhiDisclosureMode) {
    if mode == PhiDisclosureMode::Full {
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                match key.as_str() {
                    "patient_name"
                    | "display_name"
                    | "preferred_name"
                    | "legal_name"
                    | "responsible_party_name" => {
                        if let Value::String(text) = val {
                            *text = format_name_for_mode(text, mode);
                        }
                    }
                    "first_name" => {
                        if mode == PhiDisclosureMode::Sanitized
                            && let Value::String(text) = val
                            && let Some(ch) = first_alpha_upper(text)
                        {
                            *text = format!("{ch}.");
                        }
                    }
                    "last_name" => {
                        if let Value::String(text) = val
                            && let Some(ch) = first_alpha_upper(text)
                        {
                            *text = format!("{ch}.");
                        }
                    }
                    "birth_date" | "dob" | "date_of_birth" => {
                        if let Value::String(text) = val {
                            *text = mask_birth_date(text, mode);
                        }
                    }
                    "chart_number" => {
                        if let Value::String(text) = val {
                            *text = mask_chart_number(text, mode);
                        }
                    }
                    "member_id" | "ssn" => {
                        if let Value::String(text) = val
                            && !text.starts_with("****")
                        {
                            *text = mask_identifier(text);
                        }
                    }
                    "phone" | "mobile_phone" | "home_phone" | "work_phone" | "email"
                    | "address" | "street" | "street_address" | "postal_code" | "zip" => {
                        if let Value::String(text) = val
                            && !text.is_empty()
                        {
                            *text = "[redacted]".to_string();
                        }
                    }
                    _ => sanitize_phi_value(val, mode),
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_phi_value(item, mode);
            }
        }
        _ => {}
    }
}
