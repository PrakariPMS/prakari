use std::io::{self, IsTerminal};
use std::process::ExitCode;

use api::admin::{self, USAGE};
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

fn main() -> ExitCode {
    let command = match admin::parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(failure) => {
            eprintln!("{failure}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let outcome =
        password_for(&command).and_then(|password| admin::run(&command, &password, Clock::System));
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
