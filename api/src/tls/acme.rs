use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use chrono::{Duration, NaiveDateTime};
use prakari::dates::instant_text;

use crate::tls::TlsClock;
use crate::tls::dns::{BoxFuture, DnsError, PrakariDnsClient, is_private_lan_ip};
use crate::tls::listener::LiveCertResolver;
use crate::tls::storage::{
    CertMetadata, EnrolmentState, RenewalFailureKind, RenewalFailureReason, TlsStorage,
    is_valid_label,
};

pub const EXPIRY_WARNING_DAYS: i64 = 21;
pub const RETRY_BACKOFF_HOURS: i64 = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcmeError {
    ServiceUnreachable(String),
    DnsNotPropagated(String),
    RateLimited(String),
}

impl AcmeError {
    pub fn to_failure_reason(&self) -> RenewalFailureReason {
        match self {
            AcmeError::ServiceUnreachable(detail) => RenewalFailureReason {
                kind: RenewalFailureKind::ServiceUnreachable,
                detail: detail.clone(),
            },
            AcmeError::DnsNotPropagated(detail) => RenewalFailureReason {
                kind: RenewalFailureKind::DnsNotPropagated,
                detail: detail.clone(),
            },
            AcmeError::RateLimited(detail) => RenewalFailureReason {
                kind: RenewalFailureKind::RateLimited,
                detail: detail.clone(),
            },
        }
    }
}

impl fmt::Display for AcmeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = self.to_failure_reason();
        write!(formatter, "{}: {}", reason.kind, reason.detail)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcmeChallenge {
    pub order_id: String,
    pub txt_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedCertificate {
    pub cert_pem: String,
    pub key_pem: String,
    pub issued_at: NaiveDateTime,
    pub expires_at: NaiveDateTime,
    pub serial: String,
    pub ari_window_start: Option<NaiveDateTime>,
}

pub trait AcmeClient: Send + Sync {
    fn begin_dns01_order<'a>(
        &'a self,
        account_key_pem: &'a str,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<AcmeChallenge, AcmeError>>;

    fn finalize_dns01_order<'a>(
        &'a self,
        account_key_pem: &'a str,
        challenge: &'a AcmeChallenge,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<IssuedCertificate, AcmeError>>;

    fn check_ari<'a>(
        &'a self,
        cert_pem: &'a str,
    ) -> BoxFuture<'a, Result<Option<NaiveDateTime>, AcmeError>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenewalOutcome {
    NotNeeded,
    DeferredUntilNextRetry,
    Renewed(CertMetadata),
    Failed(RenewalFailureReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiryWarning {
    pub days_remaining: i64,
    pub reason: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerError {
    Storage(String),
    NotEnrolled,
    MissingAccountKey,
    InvalidEnrolment(String),
    Dns(DnsError),
}

impl fmt::Display for ManagerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManagerError::Storage(detail) => formatter.write_str(detail),
            ManagerError::NotEnrolled => write!(formatter, "office is not enrolled for LAN TLS"),
            ManagerError::MissingAccountKey => write!(formatter, "missing ACME account key"),
            ManagerError::InvalidEnrolment(detail) => formatter.write_str(detail),
            ManagerError::Dns(failure) => write!(formatter, "{failure}"),
        }
    }
}

pub fn needs_renewal(meta: &CertMetadata, now: NaiveDateTime) -> bool {
    let (Some(issued_at), Some(expires_at)) = (meta.issued_at_utc(), meta.expires_at_utc()) else {
        return true;
    };
    if let Some(ari_start) = meta.ari_window_start_utc()
        && now >= ari_start
    {
        return true;
    }
    let lifetime_ms = (expires_at - issued_at).num_milliseconds();
    if lifetime_ms <= 0 {
        return true;
    }
    let two_thirds_ms = (lifetime_ms.saturating_mul(2)) / 3;
    let threshold = issued_at + Duration::milliseconds(two_thirds_ms);
    now >= threshold
}

pub fn compute_expiry_warning(meta: &CertMetadata, now: NaiveDateTime) -> Option<ExpiryWarning> {
    let expires_at = meta.expires_at_utc()?;
    let remaining = expires_at - now;
    if remaining > Duration::days(EXPIRY_WARNING_DAYS) {
        return None;
    }
    let days_remaining = remaining.num_seconds().div_euclid(86_400).max(0);
    if let Some(failure) = &meta.last_renewal_error {
        let reason = failure.kind.reason_text().to_string();
        let message = format!(
            "TLS certificate expires in {days_remaining} days; renewal failed: {reason} ({})",
            failure.detail
        );
        return Some(ExpiryWarning {
            days_remaining,
            reason,
            message,
        });
    }
    if needs_renewal(meta, now) {
        let reason = "renewal overdue".to_string();
        let message =
            format!("TLS certificate expires in {days_remaining} days; renewal has not completed");
        return Some(ExpiryWarning {
            days_remaining,
            reason,
            message,
        });
    }
    None
}

pub fn days_until_expiry(meta: &CertMetadata, now: NaiveDateTime) -> Option<i64> {
    let expires_at = meta.expires_at_utc()?;
    Some((expires_at - now).num_seconds().div_euclid(86_400))
}

fn dns_error_to_reason(failure: &DnsError) -> RenewalFailureReason {
    match failure {
        DnsError::RateLimited => RenewalFailureReason {
            kind: RenewalFailureKind::RateLimited,
            detail: failure.to_string(),
        },
        DnsError::Unreachable(detail) => RenewalFailureReason {
            kind: RenewalFailureKind::ServiceUnreachable,
            detail: detail.clone(),
        },
        other => RenewalFailureReason {
            kind: RenewalFailureKind::ServiceUnreachable,
            detail: other.to_string(),
        },
    }
}

pub struct CertificateManager<D, A> {
    storage: TlsStorage,
    dns: D,
    acme: A,
    resolver: Option<Arc<LiveCertResolver>>,
    clock: TlsClock,
}

impl<D, A> CertificateManager<D, A>
where
    D: PrakariDnsClient,
    A: AcmeClient,
{
    pub fn new(
        storage: TlsStorage,
        dns: D,
        acme: A,
        resolver: Option<Arc<LiveCertResolver>>,
        clock: TlsClock,
    ) -> Self {
        CertificateManager {
            storage,
            dns,
            acme,
            resolver,
            clock,
        }
    }

    pub fn storage(&self) -> &TlsStorage {
        &self.storage
    }

    pub fn attach_resolver(&mut self, resolver: Arc<LiveCertResolver>) {
        self.resolver = Some(resolver);
    }

    pub async fn enrol(
        &self,
        enrolment_code: &str,
        lan_ip: IpAddr,
        account_key_pem: &str,
    ) -> Result<EnrolmentState, ManagerError> {
        if !is_private_lan_ip(lan_ip) {
            return Err(ManagerError::Dns(DnsError::InvalidPrivateIp(lan_ip)));
        }
        let response = self
            .dns
            .enrol(enrolment_code)
            .await
            .map_err(ManagerError::Dns)?;
        if !is_valid_label(&response.label) {
            return Err(ManagerError::InvalidEnrolment(format!(
                "invalid label {}",
                response.label
            )));
        }
        let expected_hostname = format!("{}.lan.{}", response.label, response.domain);
        if response.hostname != expected_hostname {
            return Err(ManagerError::InvalidEnrolment(format!(
                "hostname {} does not match {expected_hostname}",
                response.hostname
            )));
        }
        self.dns
            .set_a_record(&response.label, &response.credential, lan_ip)
            .await
            .map_err(ManagerError::Dns)?;
        let enrolment = EnrolmentState {
            label: response.label,
            domain: response.domain,
            hostname: response.hostname,
            credential_token: response.credential,
            last_lan_ip: Some(lan_ip.to_string()),
        };
        self.storage
            .write_account_key(account_key_pem)
            .map_err(ManagerError::Storage)?;
        self.storage
            .write_enrolment(&enrolment)
            .map_err(ManagerError::Storage)?;
        Ok(enrolment)
    }

    pub async fn sync_lan_ip(&self, current_ip: IpAddr) -> Result<bool, ManagerError> {
        if !is_private_lan_ip(current_ip) {
            return Err(ManagerError::Dns(DnsError::InvalidPrivateIp(current_ip)));
        }
        let mut enrolment = self
            .storage
            .read_enrolment()
            .map_err(ManagerError::Storage)?
            .ok_or(ManagerError::NotEnrolled)?;
        let ip_text = current_ip.to_string();
        if enrolment.last_lan_ip.as_deref() == Some(ip_text.as_str()) {
            return Ok(false);
        }
        self.dns
            .set_a_record(&enrolment.label, &enrolment.credential_token, current_ip)
            .await
            .map_err(ManagerError::Dns)?;
        enrolment.last_lan_ip = Some(ip_text);
        self.storage
            .write_enrolment(&enrolment)
            .map_err(ManagerError::Storage)?;
        Ok(true)
    }

    pub async fn issue_or_renew(&self, force: bool) -> Result<RenewalOutcome, ManagerError> {
        let now = self.clock.now_utc();
        let enrolment = self
            .storage
            .read_enrolment()
            .map_err(ManagerError::Storage)?
            .ok_or(ManagerError::NotEnrolled)?;
        let account_key = self
            .storage
            .read_account_key()
            .map_err(ManagerError::Storage)?
            .ok_or(ManagerError::MissingAccountKey)?;
        let mut existing_meta = self.storage.read_meta().map_err(ManagerError::Storage)?;
        if let Some(meta) = existing_meta.as_mut()
            && !force
        {
            if let Some(cert_pem) = self
                .storage
                .read_cert_pem()
                .map_err(ManagerError::Storage)?
                && let Ok(Some(ari_start)) = self.acme.check_ari(&cert_pem).await
            {
                let ari_text = instant_text(ari_start);
                if meta.ari_window_start.as_deref() != Some(ari_text.as_str()) {
                    meta.ari_window_start = Some(ari_text);
                    self.storage
                        .write_meta(meta)
                        .map_err(ManagerError::Storage)?;
                }
            }
            if !needs_renewal(meta, now) {
                return Ok(RenewalOutcome::NotNeeded);
            }
            if meta.last_renewal_error.is_some()
                && let Some(last_attempt) = meta.last_renewal_attempt_utc()
                && now - last_attempt < Duration::hours(RETRY_BACKOFF_HOURS)
            {
                return Ok(RenewalOutcome::DeferredUntilNextRetry);
            }
        }
        let outcome = self.run_dns01_issuance(&enrolment, &account_key).await;
        match outcome {
            Ok(issued) => {
                self.storage
                    .write_cert_and_key(&issued.cert_pem, &issued.key_pem)
                    .map_err(ManagerError::Storage)?;
                let meta = CertMetadata::from_instants(
                    issued.issued_at,
                    issued.expires_at,
                    issued.serial,
                    issued.ari_window_start,
                );
                self.storage
                    .write_meta(&meta)
                    .map_err(ManagerError::Storage)?;
                if let Some(resolver) = &self.resolver {
                    resolver
                        .reload_from_pem(&issued.cert_pem, &issued.key_pem)
                        .map_err(ManagerError::Storage)?;
                }
                Ok(RenewalOutcome::Renewed(meta))
            }
            Err(reason) => {
                if let Some(mut meta) = existing_meta {
                    meta.last_renewal_error = Some(reason.clone());
                    meta.last_renewal_attempt = Some(instant_text(now));
                    self.storage
                        .write_meta(&meta)
                        .map_err(ManagerError::Storage)?;
                }
                Ok(RenewalOutcome::Failed(reason))
            }
        }
    }

    pub fn expiry_warning(&self) -> Result<Option<ExpiryWarning>, ManagerError> {
        let now = self.clock.now_utc();
        let Some(meta) = self.storage.read_meta().map_err(ManagerError::Storage)? else {
            return Ok(None);
        };
        Ok(compute_expiry_warning(&meta, now))
    }

    async fn run_dns01_issuance(
        &self,
        enrolment: &EnrolmentState,
        account_key: &str,
    ) -> Result<IssuedCertificate, RenewalFailureReason> {
        let challenge = self
            .acme
            .begin_dns01_order(account_key, &enrolment.hostname)
            .await
            .map_err(|failure| failure.to_failure_reason())?;
        self.dns
            .set_txt_record(
                &enrolment.label,
                &enrolment.credential_token,
                &challenge.txt_value,
            )
            .await
            .map_err(|failure| dns_error_to_reason(&failure))?;
        let finalized = self
            .acme
            .finalize_dns01_order(account_key, &challenge, &enrolment.hostname)
            .await;
        let _ = self
            .dns
            .remove_txt_record(&enrolment.label, &enrolment.credential_token)
            .await;
        finalized.map_err(|failure| failure.to_failure_reason())
    }
}
