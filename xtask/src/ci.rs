use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::{lifecycle, platform, repo_root, versions};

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

fn exclude_args() -> &'static [&'static str] {
    if cfg!(windows) {
        &[]
    } else {
        &["--exclude", "hub-desktop"]
    }
}

/// Tests and clippy cover the code behind the test-only switches too.
fn test_features() -> &'static [&'static str] {
    if cfg!(windows) {
        &["--features", "hub-cli/test-hooks,hub-desktop/test-hooks"]
    } else {
        &["--features", "hub-cli/test-hooks"]
    }
}

fn status_ok(cmd: &mut Command) -> bool {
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
                let part = part.trim();
                let n = part.strip_suffix(" passed")?;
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

pub fn npm_ci(ui: &Path) -> bool {
    if !status_ok(Command::new(npm_program("npm")).arg("ci").current_dir(ui)) {
        return false;
    }
    if cfg!(windows) {
        return status_ok(
            Command::new(npm_program("npm"))
                .args(["run", "build"])
                .current_dir(ui),
        );
    }
    true
}

fn cargo_test(root: &Path) -> bool {
    let mut child = match Command::new(cargo_program())
        .args(["test", "--workspace"])
        .args(exclude_args())
        .args(test_features())
        // Prints what passing tests wrote, e.g. the connect timings.
        .args(["--", "--show-output"])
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
    match child.wait() {
        Ok(s) if s.success() => {}
        _ => return false,
    }
    let passed = count_cargo_passed(&captured);
    if passed == 0 {
        eprintln!("cargo test ran 0 tests");
        return false;
    }
    println!("cargo test: {passed} passed");
    true
}

fn vitest(root: &Path, ui: &Path) -> bool {
    let report = root.join("target").join("vitest-report.json");
    let _ = std::fs::remove_file(&report);
    let ok = status_ok(
        Command::new(npm_program("npx"))
            .args(["vitest", "run", "--reporter=default", "--reporter=json"])
            .arg(format!("--outputFile={}", report.display()))
            .current_dir(ui),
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
    true
}

const STEPS: &[&str] = &[
    "npm ci",
    "cargo fmt",
    "cargo clippy",
    "cargo test",
    "check-platform",
    "check-versions",
    "vitest",
    "desktop-lifecycle",
];

fn run_step(name: &str, root: &Path, ui: &Path) -> bool {
    match name {
        "npm ci" => npm_ci(ui),
        "cargo fmt" => status_ok(
            Command::new(cargo_program())
                .args(["fmt", "--all", "--check"])
                .current_dir(root),
        ),
        "cargo clippy" => status_ok(
            Command::new(cargo_program())
                .args(["clippy", "--workspace", "--all-targets"])
                .args(exclude_args())
                .args(test_features())
                .args(["--", "-D", "warnings"])
                .current_dir(root),
        ),
        "cargo test" => cargo_test(root),
        "check-platform" => platform::run(),
        "check-versions" => versions::run(None),
        "vitest" => vitest(root, ui),
        // Windows only; it prints a line and passes elsewhere. `npm ci` above built the UI.
        "desktop-lifecycle" => lifecycle::run(None, false),
        _ => unreachable!("unknown step {name}"),
    }
}

pub fn run() -> bool {
    let root = repo_root();
    let ui = root.join("desktop").join("ui");
    for &name in STEPS {
        println!("==> {name}");
        if !run_step(name, &root, &ui) {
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
        let out = "running 3 tests\n\
                   test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\
                   test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\
                   test result: FAILED. 12 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s\n";
        assert_eq!(count_cargo_passed(out), 15);
    }

    #[test]
    fn all_zero_passed_is_zero() {
        let out = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\
                   test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(count_cargo_passed(out), 0);
    }

    #[test]
    fn no_test_result_line_is_zero() {
        assert_eq!(count_cargo_passed("error: could not compile\n"), 0);
    }

    #[test]
    fn vitest_zero_total() {
        assert_eq!(count_vitest_total(r#"{"numTotalTests":0}"#), Some(0));
    }

    #[test]
    fn vitest_three_total() {
        assert_eq!(
            count_vitest_total(r#"{"numTotalTests":3,"numPassedTests":3}"#),
            Some(3)
        );
    }
}
