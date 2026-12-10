use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{HeaderMap, Method, Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

use crate::mcp::protocol::MCP_PROTOCOL_VERSION;
use crate::mcp::session::MCP_SESSION_ID_HEADER;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const TEARDOWN_MAX_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct StdioProxyOptions {
    pub ca_cert: Option<PathBuf>,
    pub timeout: Duration,
}

impl Default for StdioProxyOptions {
    fn default() -> Self {
        Self {
            ca_cert: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

enum IncomingFrame {
    Request(Value),
    Notification,
    Other,
}

fn classify_frame(payload: &str) -> IncomingFrame {
    match serde_json::from_str::<Value>(payload) {
        Ok(Value::Object(map)) => match map.get("id") {
            Some(id) => IncomingFrame::Request(id.clone()),
            None if map.contains_key("method") => IncomingFrame::Notification,
            None => IncomingFrame::Other,
        },
        _ => IncomingFrame::Other,
    }
}

fn build_tls_config(ca_cert: Option<&Path>) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(path) = ca_cert {
        let file = File::open(path)
            .map_err(|err| format!("failed to open CA cert '{}': {err}", path.display()))?;
        let mut reader = BufReader::new(file);
        let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| format!("failed to parse CA cert '{}': {err}", path.display()))?;
        if certs.is_empty() {
            return Err(format!(
                "no PEM certificates found in CA cert '{}'",
                path.display()
            ));
        }
        let (added, _) = roots.add_parsable_certificates(certs);
        if added == 0 {
            return Err(format!(
                "no valid certificates loaded from CA cert '{}'",
                path.display()
            ));
        }
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|err| format!("failed to configure TLS client: {err}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(Arc::new(config))
}

async fn send_over_stream<IO>(
    io: TokioIo<IO>,
    req: Request<Full<Bytes>>,
) -> Result<(StatusCode, HeaderMap, Bytes), String>
where
    IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|err| format!("HTTP handshake failed: {err}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| format!("MCP HTTP request failed: {err}"))?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .map_err(|err| format!("failed reading MCP response body: {err}"))?
        .to_bytes();
    Ok((status, headers, bytes))
}

struct ParsedEndpoint {
    is_tls: bool,
    host: String,
    connect_host: String,
    port: u16,
    host_header: String,
    path_and_query: String,
}

fn parse_endpoint(endpoint: &str) -> Result<ParsedEndpoint, String> {
    let uri: Uri = endpoint
        .parse()
        .map_err(|err| format!("invalid MCP endpoint URL '{endpoint}': {err}"))?;
    let is_tls = match uri.scheme_str() {
        None | Some("http") => false,
        Some("https") => true,
        Some(other) => {
            return Err(format!(
                "unsupported MCP endpoint scheme '{other}' (expected http or https)"
            ));
        }
    };
    let host = uri
        .host()
        .ok_or_else(|| format!("MCP endpoint URL '{endpoint}' is missing a host"))?;
    let default_port = if is_tls { 443 } else { 80 };
    let port = uri.port_u16().unwrap_or(default_port);
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/mcp");
    let connect_host = host.trim_start_matches('[').trim_end_matches(']');
    let host_header = match uri.port_u16() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    Ok(ParsedEndpoint {
        is_tls,
        host: host.to_string(),
        connect_host: connect_host.to_string(),
        port,
        host_header,
        path_and_query: path_and_query.to_string(),
    })
}

async fn execute_http_request(
    parsed: &ParsedEndpoint,
    req: Request<Full<Bytes>>,
    tls_config: Option<&Arc<ClientConfig>>,
    timeout: Duration,
) -> Result<(StatusCode, HeaderMap, Bytes), String> {
    let tls_arc = if parsed.is_tls {
        Some(match tls_config {
            Some(cfg) => Arc::clone(cfg),
            None => build_tls_config(None)?,
        })
    } else {
        None
    };

    let connect_host = parsed.connect_host.clone();
    let host = parsed.host.clone();
    let port = parsed.port;

    let io_future = async move {
        let tcp = TcpStream::connect((connect_host.as_str(), port))
            .await
            .map_err(|err| format!("failed to connect to {host}:{port}: {err}"))?;
        if let Some(config) = tls_arc {
            let connector = TlsConnector::from(config);
            let server_name = ServerName::try_from(connect_host.clone())
                .map_err(|err| format!("invalid TLS server name '{connect_host}': {err}"))?;
            let tls_stream = connector
                .connect(server_name, tcp)
                .await
                .map_err(|err| format!("TLS handshake with {host}:{port} failed: {err}"))?;
            send_over_stream(TokioIo::new(tls_stream), req).await
        } else {
            send_over_stream(TokioIo::new(tcp), req).await
        }
    };

    tokio::time::timeout(timeout, io_future)
        .await
        .map_err(|_| format!("MCP HTTP request timed out after {}s", timeout.as_secs()))?
}

async fn forward_with_tls_config(
    endpoint: &str,
    bearer_token: &str,
    session_id: Option<&str>,
    payload: &str,
    tls_config: Option<&Arc<ClientConfig>>,
    timeout: Duration,
) -> Result<(Option<String>, Option<String>), String> {
    let parsed = parse_endpoint(endpoint)?;
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(&parsed.path_and_query)
        .header(header::HOST, &parsed.host_header)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", MCP_PROTOCOL_VERSION)
        .header(header::AUTHORIZATION, format!("Bearer {bearer_token}"));
    if let Some(sid) = session_id {
        builder = builder.header(MCP_SESSION_ID_HEADER, sid);
    }
    let req = builder
        .body(Full::new(Bytes::from(payload.as_bytes().to_vec())))
        .map_err(|err| format!("failed to build HTTP request: {err}"))?;

    let (status, headers, bytes) = execute_http_request(&parsed, req, tls_config, timeout).await?;
    let returned_session = headers
        .get(MCP_SESSION_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToString::to_string);

    if status.as_u16() == 202 || bytes.is_empty() {
        return Ok((None, returned_session));
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|err| format!("MCP server returned non-UTF-8 body: {err}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {}: {}", status.as_u16(), text));
    }
    Ok((Some(text), returned_session))
}

async fn delete_mcp_session(
    endpoint: &str,
    bearer_token: &str,
    session_id: &str,
    tls_config: Option<&Arc<ClientConfig>>,
    timeout: Duration,
) {
    let Ok(parsed) = parse_endpoint(endpoint) else {
        return;
    };
    let Ok(req) = Request::builder()
        .method(Method::DELETE)
        .uri(&parsed.path_and_query)
        .header(header::HOST, &parsed.host_header)
        .header("mcp-protocol-version", MCP_PROTOCOL_VERSION)
        .header(header::AUTHORIZATION, format!("Bearer {bearer_token}"))
        .header(MCP_SESSION_ID_HEADER, session_id)
        .body(Full::new(Bytes::new()))
    else {
        return;
    };
    let _ = execute_http_request(&parsed, req, tls_config, timeout.min(TEARDOWN_MAX_TIMEOUT)).await;
}

pub async fn forward_jsonrpc_http(
    endpoint: &str,
    bearer_token: &str,
    payload: &str,
) -> Result<Option<String>, String> {
    forward_jsonrpc_http_with_options(
        endpoint,
        bearer_token,
        payload,
        &StdioProxyOptions::default(),
    )
    .await
}

pub async fn forward_jsonrpc_http_with_options(
    endpoint: &str,
    bearer_token: &str,
    payload: &str,
    options: &StdioProxyOptions,
) -> Result<Option<String>, String> {
    let tls_config = prepare_endpoint_tls(endpoint, options)?;
    let (body, _) = forward_with_tls_config(
        endpoint,
        bearer_token,
        None,
        payload,
        tls_config.as_ref(),
        options.timeout,
    )
    .await?;
    Ok(body)
}

fn prepare_endpoint_tls(
    endpoint: &str,
    options: &StdioProxyOptions,
) -> Result<Option<Arc<ClientConfig>>, String> {
    let parsed = parse_endpoint(endpoint)?;
    if parsed.is_tls {
        Ok(Some(build_tls_config(options.ca_cert.as_deref())?))
    } else {
        Ok(None)
    }
}

async fn forward_line(
    endpoint: &str,
    bearer_token: &str,
    session_id: &mut Option<String>,
    tls_config: Option<&Arc<ClientConfig>>,
    timeout: Duration,
    trimmed: &str,
) -> Option<String> {
    let frame = classify_frame(trimmed);
    match forward_with_tls_config(
        endpoint,
        bearer_token,
        session_id.as_deref(),
        trimmed,
        tls_config,
        timeout,
    )
    .await
    {
        Ok((response, returned_session)) => {
            if let Some(new_sid) = returned_session {
                *session_id = Some(new_sid);
            }
            response
        }
        Err(err) => {
            let reply_id = match frame {
                IncomingFrame::Notification => return None,
                IncomingFrame::Request(id) => id,
                IncomingFrame::Other => Value::Null,
            };
            let fallback = json!({
                "jsonrpc": "2.0",
                "id": reply_id,
                "error": {
                    "code": -32603,
                    "message": err,
                }
            });
            Some(fallback.to_string())
        }
    }
}

fn write_response_line<W: Write>(writer: &mut W, response: &str) -> Result<(), String> {
    writeln!(writer, "{response}").map_err(|err| format!("failed writing stdout: {err}"))?;
    writer
        .flush()
        .map_err(|err| format!("failed flushing stdout: {err}"))
}

pub async fn run_stdio_proxy<R, W>(
    endpoint: &str,
    bearer_token: &str,
    reader: R,
    writer: W,
) -> Result<(), String>
where
    R: BufRead,
    W: Write,
{
    run_stdio_proxy_with_options(
        endpoint,
        bearer_token,
        &StdioProxyOptions::default(),
        reader,
        writer,
    )
    .await
}

pub async fn run_stdio_proxy_with_options<R, W>(
    endpoint: &str,
    bearer_token: &str,
    options: &StdioProxyOptions,
    mut reader: R,
    mut writer: W,
) -> Result<(), String>
where
    R: BufRead,
    W: Write,
{
    let tls_config = prepare_endpoint_tls(endpoint, options)?;
    let mut session_id: Option<String> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|err| format!("failed reading stdin: {err}"))?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = forward_line(
            endpoint,
            bearer_token,
            &mut session_id,
            tls_config.as_ref(),
            options.timeout,
            trimmed,
        )
        .await
        {
            write_response_line(&mut writer, &response)?;
        }
    }
    if let Some(sid) = session_id.as_deref() {
        delete_mcp_session(
            endpoint,
            bearer_token,
            sid,
            tls_config.as_ref(),
            options.timeout,
        )
        .await;
    }
    Ok(())
}

pub async fn run_stdio_bridge(
    endpoint: &str,
    bearer_token: &str,
    options: &StdioProxyOptions,
) -> Result<(), String> {
    let tls_config = prepare_endpoint_tls(endpoint, options)?;
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(16);
    std::thread::spawn(move || {
        let stdin = io::stdin();
        let mut lock = stdin.lock();
        let mut line = String::new();
        loop {
            line.clear();
            match lock.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if tx.blocking_send(Ok(trimmed.to_string())).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.blocking_send(Err(format!("failed reading stdin: {err}")));
                    break;
                }
            }
        }
    });

    let mut session_id: Option<String> = None;
    while let Some(item) = rx.recv().await {
        let trimmed = item?;
        if let Some(response) = forward_line(
            endpoint,
            bearer_token,
            &mut session_id,
            tls_config.as_ref(),
            options.timeout,
            &trimmed,
        )
        .await
        {
            let stdout = io::stdout();
            let mut out = stdout.lock();
            write_response_line(&mut out, &response)?;
        }
    }
    if let Some(sid) = session_id.as_deref() {
        delete_mcp_session(
            endpoint,
            bearer_token,
            sid,
            tls_config.as_ref(),
            options.timeout,
        )
        .await;
    }
    Ok(())
}
