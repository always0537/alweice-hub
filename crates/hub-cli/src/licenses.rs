use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;

pub const LICENSES: &str = include_str!("../THIRD-PARTY-LICENSES.txt");

pub fn print() -> ExitCode {
    match io::stdout().write_all(LICENSES.as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            eprintln!("Cannot print the licenses: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}
