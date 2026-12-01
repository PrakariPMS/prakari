use std::fmt;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::tls::storage::is_valid_label;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub fn is_private_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
        }
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrolmentResponse {
    pub label: String,
    pub domain: String,
    pub hostname: String,
    pub credential: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsError {
    InvalidPrivateIp(IpAddr),
    InvalidLabel(String),
    Unauthorized,
    RateLimited,
    Unreachable(String),
    Protocol(String),
}

impl fmt::Display for DnsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DnsError::InvalidPrivateIp(ip) => {
                write!(
                    formatter,
                    "{ip} is not an RFC 1918 IPv4 or IPv6 ULA address"
                )
            }
            DnsError::InvalidLabel(label) => {
                write!(formatter, "{label} is not an 8-character base32 label")
            }
            DnsError::Unauthorized => write!(formatter, "prakari-dns rejected the credential"),
            DnsError::RateLimited => write!(formatter, "prakari-dns rate limit reached"),
            DnsError::Unreachable(detail) => write!(formatter, "prakari-dns unreachable: {detail}"),
            DnsError::Protocol(detail) => write!(formatter, "prakari-dns protocol error: {detail}"),
        }
    }
}

pub trait PrakariDnsClient: Send + Sync {
    fn enrol<'a>(
        &'a self,
        enrolment_code: &'a str,
    ) -> BoxFuture<'a, Result<EnrolmentResponse, DnsError>>;

    fn set_a_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        ip: IpAddr,
    ) -> BoxFuture<'a, Result<(), DnsError>>;

    fn set_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>>;

    fn remove_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>>;
}

#[derive(Debug, Clone)]
pub struct HttpPrakariDnsClient {
    base_url: String,
}

#[derive(Serialize)]
struct EnrolBody<'a> {
    enrolment_code: &'a str,
}

#[derive(Serialize)]
struct SetABody {
    ip: String,
}

#[derive(Serialize)]
struct SetTxtBody<'a> {
    value: &'a str,
}

impl HttpPrakariDnsClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let url = base_url.into().trim_end_matches('/').to_string();
        HttpPrakariDnsClient { base_url: url }
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        body: Option<Vec<u8>>,
    ) -> Result<(StatusCode, Vec<u8>), DnsError> {
        let full_url = format!("{}{}", self.base_url, path);
        http_exchange(method, &full_url, bearer, None, body)
            .await
            .map_err(DnsError::Unreachable)
    }
}

impl PrakariDnsClient for HttpPrakariDnsClient {
    fn enrol<'a>(
        &'a self,
        enrolment_code: &'a str,
    ) -> BoxFuture<'a, Result<EnrolmentResponse, DnsError>> {
        Box::pin(async move {
            let payload = serde_json::to_vec(&EnrolBody { enrolment_code })
                .map_err(|failure| DnsError::Protocol(failure.to_string()))?;
            let (status, bytes) = self
                .send_json(Method::POST, "/v1/enrol", None, Some(payload))
                .await?;
            match status {
                StatusCode::OK => serde_json::from_slice(&bytes)
                    .map_err(|failure| DnsError::Protocol(failure.to_string())),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(DnsError::Unauthorized),
                StatusCode::TOO_MANY_REQUESTS => Err(DnsError::RateLimited),
                other => Err(DnsError::Protocol(format!("unexpected status {other}"))),
            }
        })
    }

    fn set_a_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        ip: IpAddr,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            if !is_valid_label(label) {
                return Err(DnsError::InvalidLabel(label.to_string()));
            }
            if !is_private_lan_ip(ip) {
                return Err(DnsError::InvalidPrivateIp(ip));
            }
            let payload = serde_json::to_vec(&SetABody { ip: ip.to_string() })
                .map_err(|failure| DnsError::Protocol(failure.to_string()))?;
            let path = format!("/v1/records/{label}/a");
            let (status, _) = self
                .send_json(Method::PUT, &path, Some(token), Some(payload))
                .await?;
            map_mutation_status(status)
        })
    }

    fn set_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            if !is_valid_label(label) {
                return Err(DnsError::InvalidLabel(label.to_string()));
            }
            let payload = serde_json::to_vec(&SetTxtBody { value })
                .map_err(|failure| DnsError::Protocol(failure.to_string()))?;
            let path = format!("/v1/records/{label}/txt");
            let (status, _) = self
                .send_json(Method::PUT, &path, Some(token), Some(payload))
                .await?;
            map_mutation_status(status)
        })
    }

    fn remove_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            if !is_valid_label(label) {
                return Err(DnsError::InvalidLabel(label.to_string()));
            }
            let path = format!("/v1/records/{label}/txt");
            let (status, _) = self
                .send_json(Method::DELETE, &path, Some(token), None)
                .await?;
            map_mutation_status(status)
        })
    }
}

fn map_mutation_status(status: StatusCode) -> Result<(), DnsError> {
    match status {
        StatusCode::OK | StatusCode::NO_CONTENT => Ok(()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(DnsError::Unauthorized),
        StatusCode::TOO_MANY_REQUESTS => Err(DnsError::RateLimited),
        other => Err(DnsError::Protocol(format!("unexpected status {other}"))),
    }
}

pub(crate) async fn http_exchange(
    method: Method,
    url: &str,
    bearer: Option<&str>,
    accept: Option<&str>,
    body: Option<Vec<u8>>,
) -> Result<(StatusCode, Vec<u8>), String> {
    let uri: Uri = url
        .parse()
        .map_err(|failure| format!("invalid url {url}: {failure}"))?;
    let scheme = uri.scheme_str().unwrap_or("https");
    let host = uri
        .host()
        .ok_or_else(|| format!("missing host in url {url}"))?
        .to_string();
    let port = uri.port_u16().unwrap_or(match scheme {
        "http" => 80,
        _ => 443,
    });
    let host_header = match uri.port_u16() {
        Some(explicit) => format!("{host}:{explicit}"),
        None => host.clone(),
    };
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
    let mut builder = Request::builder()
        .method(method)
        .uri(path_and_query)
        .header(header::HOST, host_header);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(accept_value) = accept {
        builder = builder.header(header::ACCEPT, accept_value);
    }
    let payload = match body {
        Some(bytes) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Full::new(Bytes::from(bytes))
        }
        None => Full::new(Bytes::new()),
    };
    let request = builder
        .body(payload)
        .map_err(|failure| format!("cannot build request: {failure}"))?;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|failure| format!("connect {host}:{port}: {failure}"))?;
    if scheme == "http" {
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tcp))
            .await
            .map_err(|failure| format!("http handshake: {failure}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = sender
            .send_request(request)
            .await
            .map_err(|failure| format!("http request: {failure}"))?;
        let status = response.status();
        let collected = response
            .into_body()
            .collect()
            .await
            .map_err(|failure| format!("read response: {failure}"))?;
        Ok((status, collected.to_bytes().to_vec()))
    } else {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|failure| format!("tls client config: {failure}"))?
                .with_root_certificates(roots)
                .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));
        let server_name = ServerName::try_from(host.clone())
            .map_err(|failure| format!("invalid tls server name {host}: {failure}"))?;
        let tls_stream = connector
            .connect(server_name, tcp)
            .await
            .map_err(|failure| format!("tls handshake {host}: {failure}"))?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .map_err(|failure| format!("https handshake: {failure}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = sender
            .send_request(request)
            .await
            .map_err(|failure| format!("https request: {failure}"))?;
        let status = response.status();
        let collected = response
            .into_body()
            .collect()
            .await
            .map_err(|failure| format!("read response: {failure}"))?;
        Ok((status, collected.to_bytes().to_vec()))
    }
}
