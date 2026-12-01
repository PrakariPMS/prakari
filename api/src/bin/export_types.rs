use std::process::ExitCode;

use api::types_ts;

fn main() -> ExitCode {
    match std::fs::write(types_ts::OUTPUT_PATH, types_ts::render()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("cannot write {}: {failure}", types_ts::OUTPUT_PATH);
            ExitCode::FAILURE
        }
    }
}
