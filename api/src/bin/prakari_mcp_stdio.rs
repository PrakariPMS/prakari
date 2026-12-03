use std::env;
use std::io;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let mut url =
        env::var("PRAKARI_MCP_URL").unwrap_or_else(|_| "http://127.0.0.1:8080/mcp".to_string());
    let mut token = env::var("PRAKARI_MCP_TOKEN").ok();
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
            "--help" | "-h" => {
                eprintln!("usage: prakari-mcp-stdio --url <http://host:port/mcp> --token <bearer>");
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
    let stdin = io::stdin();
    let stdout = io::stdout();
    match api::mcp::stdio::run_stdio_proxy(&url, &token, stdin.lock(), stdout.lock()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("prakari-mcp-stdio error: {err}");
            ExitCode::FAILURE
        }
    }
}
