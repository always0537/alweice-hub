mod ci;
mod platform;
mod versions;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <command>

  ci                        Run every check
  check-platform            Check that OS-specific code stays in hub-platform
  check-versions [--tag T]  Check that every version matches (and the tag)
";

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the repo root")
        .to_path_buf()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ok = match args.first().map(String::as_str) {
        Some("ci") if args.len() == 1 => ci::run(),
        Some("check-platform") if args.len() == 1 => platform::run(),
        Some("check-versions") => match args.get(1..).unwrap_or_default() {
            [] => versions::run(None),
            [flag, tag] if flag == "--tag" => versions::run(Some(tag)),
            _ => {
                eprint!("{USAGE}");
                false
            }
        },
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
