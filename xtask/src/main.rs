mod ci;
mod dist;
mod e2e;
mod kinds;
mod platform;
mod smoke;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <command>

  ci              Run every check: fmt, clippy, tests, check-platform, check-kinds,
                  check-cli-core, web build and tests
  check-platform  Check that OS-specific code stays in hub-platform (integration tests in
                  crates/*/tests/, tests.rs files and build.rs are not checked)
  check-kinds     Check that only the agent adapters name an agent kind
  check-cli-core  Check that the CLI uses hub-core only in serve.rs and password.rs, and
                  hub_core::config in config.rs
  dist [--debug]  Build the web app and the executable into target/release (or target/debug),
                  with the web app in alweice-web/ next to the executable
  e2e             dist --debug, then the Playwright tests against a core on a temporary
                  data folder and a free port
  smoke-scan      dist --debug, then `agent scan --json` against a core on a temporary data
                  folder and port 7801, with this machine's real home folder and PATH
";

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the repo root")
        .to_path_buf()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ok = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["ci"] => ci::run(),
        ["check-platform"] => platform::run(),
        ["check-kinds"] => kinds::run_kinds(),
        ["check-cli-core"] => kinds::run_cli_core(),
        ["smoke-scan"] => smoke::run(),
        ["dist"] => dist::run(false, false),
        ["dist", "--debug"] => dist::run(true, false),
        ["e2e"] => e2e::run(),
        _ => {
            eprint!("{USAGE}");
            false
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
