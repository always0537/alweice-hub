//! `cargo xtask ci`: every check CI runs, in order; stops at the first failure.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::{kinds, platform, repo_root};

/// `Command::new("npm")` does not find `npm.cmd` on Windows.
pub fn npm_program(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_string()
    }
}

/// Variables `cargo run` sets for the package it runs (`CARGO_PKG_NAME`, `CARGO_MANIFEST_DIR`,
/// ...). ring, which xtask uses through hub-client, is fingerprinted with some of them, so a
/// nested cargo that sees them rebuilds ring and everything above it, xtask included; on Windows
/// that fails while `cargo xtask` is running the executable.
/// `crates/hub-client/src/testing/scripts.rs` keeps the same list for the cargo it runs.
fn is_package_variable(name: &str) -> bool {
    const PREFIXES: &[&str] = &["CARGO_PKG_", "CARGO_MANIFEST_", "CARGO_BIN_"];
    const NAMES: &[&str] = &[
        "CARGO_CRATE_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
        "CARGO_RUSTC_CURRENT_DIR",
        "OUT_DIR",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p)) || NAMES.contains(&name)
}

/// A cargo command without the package variables xtask was started with (see
/// `is_package_variable`), so it builds as `cargo xtask` itself did.
pub fn cargo_command() -> Command {
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()));
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_package_variable) {
            cmd.env_remove(name);
        }
    }
    cmd
}

pub fn status_ok(cmd: &mut Command) -> bool {
    match cmd.status() {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("cannot run {:?}: {e}", cmd.get_program());
            false
        }
    }
}

/// Sums the `passed` counts of every `test result:` line in cargo test output.
pub fn count_cargo_passed(output: &str) -> u64 {
    output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("test result:"))
        .filter_map(|rest| {
            rest.split(';').find_map(|part| {
                let n = part.trim().strip_suffix(" passed")?;
                n.rsplit(' ').next()?.parse::<u64>().ok()
            })
        })
        .sum()
}

/// Reads `numTotalTests` from vitest's JSON report.
pub fn count_vitest_total(json: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value["numTotalTests"].as_u64()
}

/// Tests and clippy also cover the code behind the test-only switches.
pub(crate) const TEST_FEATURES: &[&str] = &["--features", "hub-cli/test-hooks"];

/// The `cargo clippy` step's arguments; `cargo xtask warm` builds with the same ones.
pub(crate) fn clippy_args() -> Vec<&'static str> {
    [
        &["clippy", "--workspace", "--all-targets"][..],
        TEST_FEATURES,
        &["--", "-D", "warnings"],
    ]
    .concat()
}

/// The `cargo test` step's arguments after `test`; `cargo xtask warm` builds with the same ones.
pub(crate) fn workspace_test_args() -> Vec<&'static str> {
    [&["--workspace"][..], TEST_FEATURES].concat()
}

pub fn npm(web: &Path, args: &[&str]) -> bool {
    status_ok(Command::new(npm_program("npm")).args(args).current_dir(web))
}

/// The release build of `hub-client`, without `test-hooks`: the code behind
/// `#[cfg(not(feature = "test-hooks"))]` and `tests/production.rs`, which the steps above (with
/// `test-hooks` on for the whole workspace) never build.
pub(crate) const RELEASE_CLIPPY: &[&str] = &[
    "clippy",
    "-p",
    "hub-client",
    "--all-targets",
    "--",
    "-D",
    "warnings",
];
pub(crate) const RELEASE_TEST: &[&str] = &["-p", "hub-client", "--test", "production"];

/// `cargo test <args>`, its output shown; fails when cargo fails or no test ran.
fn cargo_test(root: &Path, args: &[&str]) -> bool {
    let mut child = match cargo_command()
        .arg("test")
        .args(args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot run cargo test: {e}");
            return false;
        }
    };
    let mut captured = String::new();
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("{line}");
            captured.push_str(&line);
            captured.push('\n');
        }
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return false;
    }
    let passed = count_cargo_passed(&captured);
    if passed == 0 {
        eprintln!("cargo test ran 0 tests");
        return false;
    }
    println!("cargo test: {passed} passed");
    true
}

fn vitest(root: &Path, web: &Path) -> bool {
    let report = root.join("target").join("vitest-report.json");
    let _ = std::fs::remove_file(&report);
    let ok = status_ok(
        Command::new(npm_program("npx"))
            .args(["vitest", "run", "--reporter=default", "--reporter=json"])
            .arg(format!("--outputFile={}", report.display()))
            .current_dir(web),
    );
    if !ok {
        return false;
    }
    let total = std::fs::read_to_string(&report)
        .ok()
        .and_then(|json| count_vitest_total(&json))
        .unwrap_or(0);
    if total == 0 {
        eprintln!("vitest ran 0 tests");
        return false;
    }
    println!("vitest: {total} tests");
    true
}

const STEPS: &[&str] = &[
    "cargo fmt",
    "cargo clippy",
    "cargo test",
    "cargo test (release build)",
    "check-platform",
    "check-kinds",
    "check-cli-core",
    "check-versions",
    "check-workflows",
    "check-e2e-imports",
    "npm ci",
    "npm run build",
    "vitest",
];

fn run_step(name: &str, root: &Path, web: &Path) -> bool {
    match name {
        "cargo fmt" => status_ok(
            cargo_command()
                .args(["fmt", "--all", "--check"])
                .current_dir(root),
        ),
        "cargo clippy" => status_ok(cargo_command().args(clippy_args()).current_dir(root)),
        "cargo test" => cargo_test(root, &workspace_test_args()),
        "cargo test (release build)" => {
            status_ok(cargo_command().args(RELEASE_CLIPPY).current_dir(root))
                && cargo_test(root, RELEASE_TEST)
        }
        "check-platform" => platform::run(),
        "check-kinds" => kinds::run_kinds(),
        "check-cli-core" => kinds::run_cli_core(),
        "check-versions" => crate::version::run_check_versions(),
        "check-workflows" => crate::workflows::run(),
        "check-e2e-imports" => crate::e2e_imports::run(),
        "npm ci" => npm(web, &["ci"]),
        "npm run build" => npm(web, &["run", "build"]),
        "vitest" => vitest(root, web),
        _ => unreachable!("unknown step {name}"),
    }
}

pub fn run() -> bool {
    let root = repo_root();
    let web = root.join("web");
    for &name in STEPS {
        println!("==> {name}");
        if !run_step(name, &root, &web) {
            eprintln!("xtask ci: {name} failed");
            return false;
        }
    }
    println!("xtask ci: all checks passed");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_every_test_result_line() {
        let out = "test result: ok. 3 passed; 0 failed; 0 ignored\n\
                   test result: ok. 0 passed; 0 failed; 0 ignored\n\
                   test result: FAILED. 12 passed; 1 failed; 0 ignored\n";
        assert_eq!(count_cargo_passed(out), 15);
    }

    #[test]
    fn no_test_result_line_is_zero() {
        assert_eq!(count_cargo_passed("error: could not compile\n"), 0);
    }

    #[test]
    fn vitest_totals() {
        assert_eq!(count_vitest_total(r#"{"numTotalTests":0}"#), Some(0));
        assert_eq!(count_vitest_total(r#"{"numTotalTests":3}"#), Some(3));
        assert_eq!(count_vitest_total("not json"), None);
    }
}
