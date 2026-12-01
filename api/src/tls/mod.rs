pub mod acme;
pub mod dns;
pub mod listener;
pub mod rebind;
pub mod redirect;
pub mod storage;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use chrono::{Duration, NaiveDateTime, Utc};

use crate::payload::{TlsRebindRemediationPayload, TlsStatusPayload};
use crate::tls::acme::{compute_expiry_warning, days_until_expiry};
use crate::tls::listener::LiveCertResolver;
use crate::tls::rebind::RebindRemediation;
use crate::tls::redirect::FALLBACK_BANNER;
use crate::tls::storage::TlsStorage;

#[derive(Clone)]
pub enum TlsClock {
    System,
    Shared(Arc<RwLock<NaiveDateTime>>),
}

impl TlsClock {
    pub fn fixed(instant: NaiveDateTime) -> Self {
        TlsClock::Shared(Arc::new(RwLock::new(instant)))
    }

    pub fn set(&self, instant: NaiveDateTime) {
        if let TlsClock::Shared(cell) = self {
            let mut guard = cell.write().unwrap_or_else(|poison| poison.into_inner());
            *guard = instant;
        }
    }

    pub fn advance(&self, delta: Duration) {
        if let TlsClock::Shared(cell) = self {
            let mut guard = cell.write().unwrap_or_else(|poison| poison.into_inner());
            *guard += delta;
        }
    }

    pub fn now_utc(&self) -> NaiveDateTime {
        match self {
            TlsClock::System => Utc::now().naive_utc(),
            TlsClock::Shared(cell) => *cell.read().unwrap_or_else(|poison| poison.into_inner()),
        }
    }
}

#[derive(Clone)]
pub struct TlsRuntime {
    storage: TlsStorage,
    hostname: String,
    https_port: u16,
    self_check_ok: Arc<AtomicBool>,
    resolver: Arc<LiveCertResolver>,
    rebind_remediation: Arc<RwLock<Option<RebindRemediation>>>,
    clock: TlsClock,
}

impl TlsRuntime {
    pub fn load(
        storage: TlsStorage,
        https_port: u16,
        clock: TlsClock,
        initial_self_check_ok: bool,
    ) -> Result<Self, String> {
        let enrolment = storage
            .read_enrolment()?
            .ok_or_else(|| format!("missing enrolment state in {}", storage.dir().display()))?;
        let resolver = Arc::new(LiveCertResolver::from_storage(&storage)?);
        Ok(TlsRuntime {
            storage,
            hostname: enrolment.hostname,
            https_port,
            self_check_ok: Arc::new(AtomicBool::new(initial_self_check_ok)),
            resolver,
            rebind_remediation: Arc::new(RwLock::new(None)),
            clock,
        })
    }

    pub fn with_resolver(
        storage: TlsStorage,
        hostname: String,
        https_port: u16,
        resolver: Arc<LiveCertResolver>,
        clock: TlsClock,
        initial_self_check_ok: bool,
    ) -> Self {
        TlsRuntime {
            storage,
            hostname,
            https_port,
            self_check_ok: Arc::new(AtomicBool::new(initial_self_check_ok)),
            resolver,
            rebind_remediation: Arc::new(RwLock::new(None)),
            clock,
        }
    }

    pub fn storage(&self) -> &TlsStorage {
        &self.storage
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    pub fn https_port(&self) -> u16 {
        self.https_port
    }

    pub fn self_check_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.self_check_ok)
    }

    pub fn resolver(&self) -> Arc<LiveCertResolver> {
        Arc::clone(&self.resolver)
    }

    pub fn set_self_check_ok(&self, ok: bool) {
        self.self_check_ok.store(ok, Ordering::SeqCst);
    }

    pub fn set_rebind_remediation(&self, remediation: Option<RebindRemediation>) {
        let mut guard = self
            .rebind_remediation
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = remediation;
    }

    pub fn status_payload(&self) -> TlsStatusPayload {
        let now = self.clock.now_utc();
        let self_check_ok = self.self_check_ok.load(Ordering::SeqCst);
        let meta = self.storage.read_meta().ok().flatten();
        let expires_at = meta.as_ref().map(|item| item.expires_at.clone());
        let days_remaining = meta.as_ref().and_then(|item| days_until_expiry(item, now));
        let renewal_warning = meta
            .as_ref()
            .and_then(|item| compute_expiry_warning(item, now))
            .map(|warning| warning.message);
        let rebind_remediation = self
            .rebind_remediation
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .map(|item| TlsRebindRemediationPayload {
                summary: item.summary.clone(),
                dnsmasq: item.dnsmasq.clone(),
                fritzbox: item.fritzbox.clone(),
                pfsense_opnsense: item.pfsense_opnsense.clone(),
                dhcp_alternative: item.dhcp_alternative.clone(),
            });
        TlsStatusPayload {
            enabled: true,
            hostname: Some(self.hostname.clone()),
            self_check_ok,
            fallback_banner: (!self_check_ok).then(|| FALLBACK_BANNER.to_string()),
            expires_at,
            days_remaining,
            renewal_warning,
            rebind_remediation,
        }
    }
}

pub fn disabled_status_payload() -> TlsStatusPayload {
    TlsStatusPayload {
        enabled: false,
        hostname: None,
        self_check_ok: false,
        fallback_banner: None,
        expires_at: None,
        days_remaining: None,
        renewal_warning: None,
        rebind_remediation: None,
    }
}
