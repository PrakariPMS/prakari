use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};

use hyper::Method;

use crate::tls::dns::{BoxFuture, http_exchange};

pub const SELF_CHECK_INTERVAL_SECS: u64 = 300;
const CLOUDFLARE_DOH_ENDPOINT: &str = "https://cloudflare-dns.com/dns-query";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebindRemediation {
    pub summary: String,
    pub dnsmasq: String,
    pub fritzbox: String,
    pub pfsense_opnsense: String,
    pub dhcp_alternative: String,
}

impl RebindRemediation {
    pub fn for_domain(hostname: &str, domain: &str) -> Self {
        RebindRemediation {
            summary: format!(
                "Router DNS rebind protection is blocking {hostname} because it resolves to a private LAN address."
            ),
            dnsmasq: format!("dnsmasq: add rebind-domain-ok=/{domain}/"),
            fritzbox: format!(
                "Fritz!Box: add {domain} under Home Network -> Network -> Network Settings -> DNS-Rebind-Schutz"
            ),
            pfsense_opnsense: format!(
                "pfSense/OPNsense: add a domain override or Unbound custom option private-domain: \"{domain}\""
            ),
            dhcp_alternative: "Or point the office LAN DHCP DNS server at a public resolver such as 1.1.1.1 or 9.9.9.9.".to_string(),
        }
    }

    pub fn format_lines(&self) -> String {
        format!(
            "{}\n  - {}\n  - {}\n  - {}\n  - {}",
            self.summary, self.dnsmasq, self.fritzbox, self.pfsense_opnsense, self.dhcp_alternative,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebindCheck {
    Ok,
    RebindBlocked {
        hostname: String,
        domain: String,
        remediation: RebindRemediation,
    },
    PublicResolutionFailed {
        hostname: String,
        detail: String,
    },
    Mismatch {
        hostname: String,
        expected: IpAddr,
        observed: Vec<IpAddr>,
    },
}

pub trait DnsLookup: Send + Sync {
    fn resolve_system<'a>(
        &'a self,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>>;

    fn resolve_public_doh<'a>(
        &'a self,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>>;
}

#[derive(Debug, Clone, Default)]
pub struct SystemAndDohLookup;

impl DnsLookup for SystemAndDohLookup {
    fn resolve_system<'a>(
        &'a self,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>> {
        Box::pin(async move {
            let target = format!("{hostname}:443");
            let addrs = tokio::net::lookup_host(target)
                .await
                .map_err(|failure| failure.to_string())?;
            Ok(addrs.map(|addr| addr.ip()).collect())
        })
    }

    fn resolve_public_doh<'a>(
        &'a self,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>> {
        Box::pin(async move {
            let mut ips = Vec::new();
            for record_type in ["A", "AAAA"] {
                let url = format!("{CLOUDFLARE_DOH_ENDPOINT}?name={hostname}&type={record_type}");
                let (status, bytes) =
                    http_exchange(Method::GET, &url, None, Some("application/dns-json"), None)
                        .await?;
                if !status.is_success() {
                    return Err(format!("DoH query failed with status {status}"));
                }
                let value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|failure| failure.to_string())?;
                if let Some(answers) = value.get("Answer").and_then(|v| v.as_array()) {
                    for answer in answers {
                        if let Some(data) = answer.get("data").and_then(|v| v.as_str())
                            && let Ok(ip) = data.parse::<IpAddr>()
                        {
                            ips.push(ip);
                        }
                    }
                }
            }
            Ok(ips)
        })
    }
}

pub async fn check_dns_rebind(
    hostname: &str,
    domain: &str,
    expected_ip: IpAddr,
    lookup: &dyn DnsLookup,
) -> RebindCheck {
    let public = match lookup.resolve_public_doh(hostname).await {
        Ok(ips) if ips.contains(&expected_ip) => ips,
        Ok(ips) => {
            return RebindCheck::PublicResolutionFailed {
                hostname: hostname.to_string(),
                detail: format!("public DoH returned {ips:?}, expected {expected_ip}"),
            };
        }
        Err(detail) => {
            return RebindCheck::PublicResolutionFailed {
                hostname: hostname.to_string(),
                detail,
            };
        }
    };
    let _ = public;
    match lookup.resolve_system(hostname).await {
        Ok(local_ips) if local_ips.contains(&expected_ip) => RebindCheck::Ok,
        Ok(local_ips) if local_ips.is_empty() => RebindCheck::RebindBlocked {
            hostname: hostname.to_string(),
            domain: domain.to_string(),
            remediation: RebindRemediation::for_domain(hostname, domain),
        },
        Err(_) => RebindCheck::RebindBlocked {
            hostname: hostname.to_string(),
            domain: domain.to_string(),
            remediation: RebindRemediation::for_domain(hostname, domain),
        },
        Ok(observed) => RebindCheck::Mismatch {
            hostname: hostname.to_string(),
            expected: expected_ip,
            observed,
        },
    }
}

pub async fn self_check_local(
    hostname: &str,
    expected_ip: IpAddr,
    lookup: &dyn DnsLookup,
    self_check_ok: &AtomicBool,
) -> bool {
    let ok = matches!(
        lookup.resolve_system(hostname).await,
        Ok(ips) if ips.contains(&expected_ip)
    );
    self_check_ok.store(ok, Ordering::SeqCst);
    ok
}
