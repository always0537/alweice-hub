//! The `alweice-hub` executable.

use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(
    name = "alweice-hub",
    version,
    about = "Alweice Hub: the core and its command line"
)]
struct Cli {}

fn main() -> ExitCode {
    let _cli = Cli::parse();
    ExitCode::SUCCESS
}
