mod ci;
mod dist;
mod lifecycle;
mod npm;
mod platform;
mod release;
mod smoke;
mod versions;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <command>

  ci                        Run every check
  check-platform            Check that OS-specific code stays in hub-platform
  check-versions [--tag T]  Check that every version matches (and the tag)
  desktop-lifecycle [-- <test>]
                            Build the desktop app with the test switches and run its
                            lifecycle tests (Windows only)
  dist-win [--test-fail-after-stop]
                            Build the Windows installer into <target>/dist (Windows only;
                            run npm ci in desktop/ui first)
  installer-smoke --setup <exe> --fail-after-stop-setup <exe> [--allow-install]
                            Install, update and uninstall the installer and check each step
                            (CI only: it changes the machine)
  npm-assemble --native <dir> --commit <sha> --out <dir> [--allow-missing]
               [--package-version <x.y.z-tag>]
                            Build the npm package from the native executables
  release-sha256sums <dir> <out>
                            SHA256SUMS of the alweice-hub-*-win-x64.exe in <dir>
  release-latest --version <v>
                            true when <v> is at least every vX.Y.Z tag read from stdin
  npm-decision --version <v> --commit <sha>
                            Publish, skip (same commit on npm) or fail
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
        Some("desktop-lifecycle") => match args.get(1..).unwrap_or_default() {
            [] => lifecycle::run(None, true),
            [name] => lifecycle::run(Some(name), true),
            [dash, name] if dash == "--" => lifecycle::run(Some(name), true),
            _ => {
                eprint!("{USAGE}");
                false
            }
        },
        Some("check-versions") => match args.get(1..).unwrap_or_default() {
            [] => versions::run(None),
            [flag, tag] if flag == "--tag" => versions::run(Some(tag)),
            _ => {
                eprint!("{USAGE}");
                false
            }
        },
        Some("dist-win") => dist::run(&args[1..]),
        Some("installer-smoke") => smoke::run(&args[1..]),
        Some("release-sha256sums") => release::sha256sums_main(&args[1..]),
        Some("release-latest") => release::release_latest_main(&args[1..]),
        Some("npm-assemble") => npm::assemble_main(&args[1..]),
        Some("npm-decision") => npm::decision_main(&args[1..]),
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
