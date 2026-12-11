use std::env;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;

use api::admin::{self, USAGE};
use api::mcp::stdio::{StdioProxyOptions, run_stdio_bridge};
use prakari::db::Clock;

const PASSWORD_PROMPT: &str = "password: ";

fn password_for(command: &admin::Command) -> Result<String, admin::AdminError> {
    if !command.needs_password() {
        return Ok(String::new());
    }
    let stdin = io::stdin();
    if stdin.is_terminal() {
        eprint!("{PASSWORD_PROMPT}");
    }
    admin::read_password(stdin.lock())
}

fn run_mcp_stdio(url: Option<String>, token: Option<String>, ca_cert: Option<PathBuf>) -> ExitCode {
    let url = url
        .filter(|value| !value.trim().is_empty())
        .or_else(|| env::var("PRAKARI_MCP_URL").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8080/mcp".to_string());
    let token = token
        .filter(|value| !value.trim().is_empty())
        .or_else(|| env::var("PRAKARI_MCP_TOKEN").ok())
        .filter(|value| !value.trim().is_empty());
    let Some(token) = token else {
        eprintln!("missing bearer token: pass --token or set PRAKARI_MCP_TOKEN");
        return ExitCode::from(2);
    };
    let ca_cert = ca_cert.or_else(|| {
        env::var("PRAKARI_MCP_CA_CERT")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
    });
    let options = StdioProxyOptions {
        ca_cert,
        ..StdioProxyOptions::default()
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("failed to start async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_stdio_bridge(&url, &token, &options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("prakari-admin mcp-stdio error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match admin::parse(arguments.iter().cloned()) {
        Ok(command) => command,
        Err(failure) => {
            eprintln!("{failure}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if let admin::Command::McpStdio {
        url,
        token,
        ca_cert,
    } = command
    {
        return run_mcp_stdio(url, token, ca_cert);
    }
    let outcome = password_for(&command).and_then(|password| {
        admin::run_with_arguments(&command, &arguments, &password, Clock::System)
    });
    match outcome {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}
