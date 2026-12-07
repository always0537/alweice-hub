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

pub fn cargo_program() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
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
const TEST_FEATURES: &[&str] = &["--features", "hub-cli/test-hooks"];

pub fn npm(web: &Path, args: &[&str]) -> bool {
    status_ok(Command::new(npm_program("npm")).args(args).current_dir(web))
}

fn cargo_test(root: &Path) -> bool {
    let mut child = match Command::new(cargo_program())
        .args(["test", "--workspace"])
        .args(TEST_FEATURES)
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
    "check-platform",
    "check-kinds",
    "check-cli-core",
    "check-versions",
    "check-workflows",
    "npm ci",
    "npm run build",
    "vitest",
];

fn run_step(name: &str, root: &Path, web: &Path) -> bool {
    match name {
        "cargo fmt" => status_ok(
            Command::new(cargo_program())
                .args(["fmt", "--all", "--check"])
                .current_dir(root),
        ),
        "cargo clippy" => status_ok(
            Command::new(cargo_program())
                .args(["clippy", "--workspace", "--all-targets"])
                .args(TEST_FEATURES)
                .args(["--", "-D", "warnings"])
                .current_dir(root),
        ),
        "cargo test" => cargo_test(root),
        "check-platform" => platform::run(),
        "check-kinds" => kinds::run_kinds(),
        "check-cli-core" => kinds::run_cli_core(),
        "check-versions" => crate::version::run_check_versions(),
        "check-workflows" => crate::workflows::run(),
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
