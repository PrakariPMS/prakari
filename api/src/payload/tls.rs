use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TlsRebindRemediationPayload {
    pub summary: String,
    pub dnsmasq: String,
    pub fritzbox: String,
    pub pfsense_opnsense: String,
    pub dhcp_alternative: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TlsStatusPayload {
    pub enabled: bool,
    pub hostname: Option<String>,
    pub self_check_ok: bool,
    pub fallback_banner: Option<String>,
    pub expires_at: Option<String>,
    pub days_remaining: Option<i64>,
    pub renewal_warning: Option<String>,
    pub rebind_remediation: Option<TlsRebindRemediationPayload>,
}
