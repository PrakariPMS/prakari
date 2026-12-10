use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use api::mcp::stdio::{StdioProxyOptions, run_stdio_bridge};

#[tokio::main]
async fn main() -> ExitCode {
    let mut url =
        env::var("PRAKARI_MCP_URL").unwrap_or_else(|_| "http://127.0.0.1:8080/mcp".to_string());
    let mut token = env::var("PRAKARI_MCP_TOKEN").ok();
    let mut ca_cert = env::var("PRAKARI_MCP_CA_CERT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--url" => {
                if let Some(value) = args.next() {
                    url = value;
                } else {
                    eprintln!("--url requires a value");
                    return ExitCode::from(2);
                }
            }
            "--token" => {
                if let Some(value) = args.next() {
                    token = Some(value);
                } else {
                    eprintln!("--token requires a value");
                    return ExitCode::from(2);
                }
            }
            "--ca-cert" => {
                if let Some(value) = args.next() {
                    ca_cert = Some(PathBuf::from(value));
                } else {
                    eprintln!("--ca-cert requires a value");
                    return ExitCode::from(2);
                }
            }
            "--help" | "-h" => {
                eprintln!(
                    "usage: prakari-mcp-stdio --url <http(s)://host:port/mcp> [--token <bearer>] [--ca-cert <pem>]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(token) = token.filter(|t| !t.trim().is_empty()) else {
        eprintln!("missing bearer token: pass --token or set PRAKARI_MCP_TOKEN");
        return ExitCode::from(2);
    };
    let options = StdioProxyOptions {
        ca_cert,
        ..StdioProxyOptions::default()
    };
    match run_stdio_bridge(&url, &token, &options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("prakari-mcp-stdio error: {err}");
            ExitCode::FAILURE
        }
    }
}
