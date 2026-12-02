use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const COOKIE_NAME: &str = "session";
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
pub const CHALLENGE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const ENROLLMENT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

type Now = Arc<dyn Fn() -> Instant + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStatus {
    Active { user_id: String, session_id: String },
    Locked { user_id: String, session_id: String },
    Expired(String),
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLookup {
    Found(String),
    Expired(String),
    Missing,
}

struct Entry {
    session_id: String,
    user_id: String,
    last_seen: Instant,
    locked: bool,
}

#[derive(Clone)]
pub struct Sessions {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    now: Now,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions::with_clock(Arc::new(Instant::now))
    }
}

impl Sessions {
    pub fn with_clock(now: Now) -> Self {
        Sessions {
            entries: Arc::default(),
            now,
        }
    }

    pub fn open(&self, token: String, session_id: String, user_id: String) -> Vec<String> {
        let now = (self.now)();
        let mut entries = self.lock();
        let expired = take_expired(&mut entries, now);
        entries.insert(
            token,
            Entry {
                session_id,
                user_id,
                last_seen: now,
                locked: false,
            },
        );
        expired
    }

    pub fn sweep_expired(&self) -> Vec<String> {
        let now = (self.now)();
        let mut entries = self.lock();
        take_expired(&mut entries, now)
    }

    pub fn clear_all(&self) {
        self.lock().clear();
    }

    pub fn check(&self, token: &str) -> SessionStatus {
        let now = (self.now)();
        let mut entries = self.lock();
        let Some(entry) = entries.get_mut(token) else {
            return SessionStatus::Missing;
        };
        if Self::expired(entry, now) {
            let removed = entries.remove(token);
            return match removed {
                Some(entry) => SessionStatus::Expired(entry.session_id),
                None => SessionStatus::Missing,
            };
        }
        if entry.locked {
            return SessionStatus::Locked {
                user_id: entry.user_id.clone(),
                session_id: entry.session_id.clone(),
            };
        }
        entry.last_seen = now;
        SessionStatus::Active {
            user_id: entry.user_id.clone(),
            session_id: entry.session_id.clone(),
        }
    }

    pub fn user_for(&self, token: &str) -> Option<String> {
        match self.check(token) {
            SessionStatus::Active { user_id, .. } => Some(user_id),
            SessionStatus::Locked { .. } | SessionStatus::Expired(_) | SessionStatus::Missing => {
                None
            }
        }
    }

    pub fn lock_session(&self, token: &str) -> SessionLookup {
        let now = (self.now)();
        let mut entries = self.lock();
        let Some(entry) = entries.get_mut(token) else {
            return SessionLookup::Missing;
        };
        if Self::expired(entry, now) {
            return match entries.remove(token) {
                Some(entry) => SessionLookup::Expired(entry.session_id),
                None => SessionLookup::Missing,
            };
        }
        if !entry.locked {
            entry.locked = true;
            entry.last_seen = now;
        }
        SessionLookup::Found(entry.user_id.clone())
    }

    pub fn peek_user(&self, token: &str) -> SessionLookup {
        let now = (self.now)();
        let mut entries = self.lock();
        let Some(entry) = entries.get(token) else {
            return SessionLookup::Missing;
        };
        if Self::expired(entry, now) {
            return match entries.remove(token) {
                Some(entry) => SessionLookup::Expired(entry.session_id),
                None => SessionLookup::Missing,
            };
        }
        SessionLookup::Found(entry.user_id.clone())
    }

    pub fn unlock_session(&self, token: &str) -> SessionLookup {
        let now = (self.now)();
        let mut entries = self.lock();
        let Some(entry) = entries.get_mut(token) else {
            return SessionLookup::Missing;
        };
        if Self::expired(entry, now) {
            return match entries.remove(token) {
                Some(entry) => SessionLookup::Expired(entry.session_id),
                None => SessionLookup::Missing,
            };
        }
        entry.locked = false;
        entry.last_seen = now;
        SessionLookup::Found(entry.user_id.clone())
    }

    pub fn close(&self, token: &str) -> Option<String> {
        self.lock().remove(token).map(|entry| entry.session_id)
    }

    pub fn close_session(&self, session_id: &str) {
        self.lock()
            .retain(|_, entry| entry.session_id != session_id);
    }

    pub fn close_user(&self, user_id: &str) {
        self.lock().retain(|_, entry| entry.user_id != user_id);
    }

    pub fn clock(&self) -> Now {
        Arc::clone(&self.now)
    }

    fn expired(entry: &Entry, now: Instant) -> bool {
        now.saturating_duration_since(entry.last_seen) >= IDLE_TIMEOUT
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn take_expired(entries: &mut HashMap<String, Entry>, now: Instant) -> Vec<String> {
    let mut expired = Vec::new();
    entries.retain(|_, entry| {
        if Sessions::expired(entry, now) {
            expired.push(entry.session_id.clone());
            false
        } else {
            true
        }
    });
    expired
}

pub fn token_in(cookie_header: &str) -> Option<&str> {
    cookie_header
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, token)| token)
}

pub fn set_cookie(token: &str) -> String {
    format!("{COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/")
}

pub fn clear_cookie() -> String {
    format!("{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
}

#[derive(Debug, Clone)]
pub struct PendingChallenge {
    pub user_id: String,
    pub address: String,
    pub device: String,
    created_at: Instant,
}

#[derive(Clone)]
pub struct PendingChallenges {
    entries: Arc<Mutex<HashMap<String, PendingChallenge>>>,
    now: Now,
}

impl PendingChallenges {
    pub fn with_clock(now: Now) -> Self {
        PendingChallenges {
            entries: Arc::default(),
            now,
        }
    }

    pub fn create(&self, id: String, user_id: String, address: String, device: String) {
        let now = (self.now)();
        let mut entries = self.lock();
        entries.retain(|_, entry| !Self::expired(entry, now));
        entries.insert(
            id,
            PendingChallenge {
                user_id,
                address,
                device,
                created_at: now,
            },
        );
    }

    pub fn peek(&self, id: &str, address: &str) -> Option<PendingChallenge> {
        let now = (self.now)();
        let mut entries = self.lock();
        entries.retain(|_, entry| !Self::expired(entry, now));
        entries
            .get(id)
            .filter(|entry| entry.address == address)
            .cloned()
    }

    pub fn remove(&self, id: &str) {
        self.lock().remove(id);
    }

    fn expired(entry: &PendingChallenge, now: Instant) -> bool {
        now.saturating_duration_since(entry.created_at) >= CHALLENGE_TIMEOUT
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingChallenge>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct PendingEnrollment {
    secret: String,
    created_at: Instant,
}

#[derive(Clone)]
pub struct PendingEnrollments {
    entries: Arc<Mutex<HashMap<String, PendingEnrollment>>>,
    now: Now,
}

impl PendingEnrollments {
    pub fn with_clock(now: Now) -> Self {
        PendingEnrollments {
            entries: Arc::default(),
            now,
        }
    }

    pub fn store(&self, session_id: String, secret: String) {
        let now = (self.now)();
        let mut entries = self.lock();
        entries.retain(|_, entry| !Self::expired(entry, now));
        entries.insert(
            session_id,
            PendingEnrollment {
                secret,
                created_at: now,
            },
        );
    }

    pub fn get(&self, session_id: &str) -> Option<String> {
        let now = (self.now)();
        let mut entries = self.lock();
        entries.retain(|_, entry| !Self::expired(entry, now));
        entries.get(session_id).map(|entry| entry.secret.clone())
    }

    pub fn remove(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    fn expired(entry: &PendingEnrollment, now: Instant) -> bool {
        now.saturating_duration_since(entry.created_at) >= ENROLLMENT_TIMEOUT
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingEnrollment>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
