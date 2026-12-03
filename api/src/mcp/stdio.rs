use std::io::{BufRead, Write};

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, Uri, header};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

pub async fn forward_jsonrpc_http(
    endpoint: &str,
    bearer_token: &str,
    payload: &str,
) -> Result<Option<String>, String> {
    let uri: Uri = endpoint
        .parse()
        .map_err(|err| format!("invalid MCP endpoint URL '{endpoint}': {err}"))?;
    let host = uri
        .host()
        .ok_or_else(|| format!("MCP endpoint URL '{endpoint}' is missing a host"))?;
    let port = uri.port_u16().unwrap_or(80);
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/mcp");
    let stream = TcpStream::connect((host, port))
        .await
        .map_err(|err| format!("failed to connect to {host}:{port}: {err}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|err| format!("HTTP handshake failed: {err}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let host_header = match uri.port_u16() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    let req = Request::builder()
        .method(Method::POST)
        .uri(path_and_query)
        .header(header::HOST, host_header)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {bearer_token}"))
        .body(Full::new(Bytes::from(payload.as_bytes().to_vec())))
        .map_err(|err| format!("failed to build HTTP request: {err}"))?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| format!("MCP HTTP request failed: {err}"))?;
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .map_err(|err| format!("failed reading MCP response body: {err}"))?
        .to_bytes();
    if status.as_u16() == 202 || bytes.is_empty() {
        return Ok(None);
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|err| format!("MCP server returned non-UTF-8 body: {err}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {}: {}", status.as_u16(), text));
    }
    Ok(Some(text))
}

pub async fn run_stdio_proxy<R, W>(
    endpoint: &str,
    bearer_token: &str,
    mut reader: R,
    mut writer: W,
) -> Result<(), String>
where
    R: BufRead,
    W: Write,
{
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
        match forward_jsonrpc_http(endpoint, bearer_token, trimmed).await {
            Ok(Some(response)) => {
                writeln!(writer, "{response}")
                    .map_err(|err| format!("failed writing stdout: {err}"))?;
                writer
                    .flush()
                    .map_err(|err| format!("failed flushing stdout: {err}"))?;
            }
            Ok(None) => {}
            Err(err) => {
                let fallback = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": serde_json::Value::Null,
                    "error": {
                        "code": -32603,
                        "message": err,
                    }
                });
                writeln!(writer, "{fallback}")
                    .map_err(|write_err| format!("failed writing stdout: {write_err}"))?;
                writer
                    .flush()
                    .map_err(|flush_err| format!("failed flushing stdout: {flush_err}"))?;
            }
        }
    }
    Ok(())
}
