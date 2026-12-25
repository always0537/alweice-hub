//! `cargo xtask ci`: every check CI runs, in order; stops at the first failure.

use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::junit::{self, Counts, TestCase};
use crate::{kinds, nextest, platform, repo_root};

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

/// What the `rust tests` step builds and runs; `cargo xtask warm` builds with the same arguments.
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

/// A step that runs Rust tests with cargo-nextest.
struct RustTests {
    name: &'static str,
    /// Which packages, targets and features, for both `cargo test --no-run` and
    /// `cargo nextest run`: with other arguments nextest would build again.
    args: Vec<&'static str>,
    /// The `#[ignore]` tests, and only those.
    real_os: bool,
}

impl RustTests {
    fn workspace() -> RustTests {
        RustTests {
            name: "rust tests",
            args: workspace_test_args(),
            real_os: false,
        }
    }

    fn release() -> RustTests {
        RustTests {
            name: "rust tests (release build)",
            args: RELEASE_TEST.to_vec(),
            real_os: false,
        }
    }

    fn real_os() -> RustTests {
        RustTests {
            name: "rust tests (real OS)",
            args: workspace_test_args(),
            real_os: true,
        }
    }

    fn build_args(&self) -> Vec<&'static str> {
        [&["test", "--no-run"][..], &self.args].concat()
    }

    fn run_args(&self, threads: usize, env: &nextest::Env) -> Vec<String> {
        let mut args: Vec<String> = ["nextest", "run"]
            .iter()
            .chain(&self.args)
            .map(|arg| arg.to_string())
            .collect();
        args.extend(["--test-threads".to_string(), threads.to_string()]);
        if env.ci {
            args.extend(["--profile", env.profile()].map(String::from));
        }
        if self.real_os {
            args.extend(["--run-ignored", "only"].map(String::from));
        }
        args
    }

    /// The real OS step leaves out the skipped ones: with `--run-ignored only` those are all the
    /// tests without `#[ignore]`.
    fn counts_line(&self, counts: Counts) -> String {
        let Counts {
            passed,
            failed,
            skipped,
        } = counts;
        let line = format!("{}: {passed} passed, {failed} failed", self.name);
        if self.real_os {
            line
        } else {
            format!("{line}, {skipped} skipped")
        }
    }

    /// The report at `path`; the error is the line to print.
    fn read_report(&self, path: &Path) -> Result<Vec<TestCase>, String> {
        let unreadable = |e: String| format!("{}: cannot read {}: {e}", self.name, path.display());
        let xml = std::fs::read_to_string(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => {
                format!("{}: no report (nextest did not run the tests)", self.name)
            }
            _ => unreadable(e.to_string()),
        })?;
        junit::parse(&xml).map_err(unreadable)
    }

    fn run(&self, root: &Path, env: &nextest::Env) -> bool {
        self.try_run(root, env).unwrap_or_else(|message| {
            eprintln!("{message}");
            false
        })
    }

    /// Whether every test passed; the error is the line to print.
    fn try_run(&self, root: &Path, env: &nextest::Env) -> Result<bool, String> {
        nextest::check_version(nextest::installed_version_output().as_deref())?;
        let threads = nextest::threads(env)?;
        println!(
            "{}",
            nextest::threads_line(self.name, &threads, env.processors)
        );
        if !status_ok(cargo_command().args(self.build_args()).current_dir(root)) {
            return Ok(false);
        }
        // Every run with this profile writes the same file: a run that writes none must not
        // leave the numbers of the one before it.
        let report = nextest::junit_path(root, env.profile());
        match std::fs::remove_file(&report) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(format!(
                    "{}: cannot delete {}: {e}",
                    self.name,
                    report.display()
                ));
            }
            _ => {}
        }
        let ok = status_ok(
            cargo_command()
                .args(self.run_args(threads.count, env))
                .current_dir(root),
        );
        let counts = junit::counts(&self.read_report(&report)?);
        println!("{}", self.counts_line(counts));
        if counts.passed + counts.failed == 0 {
            return Err(format!("{}: no test ran", self.name));
        }
        Ok(ok)
    }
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
    "rust tests",
    "rust tests (release build)",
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

fn run_step(name: &str, root: &Path, web: &Path, env: &nextest::Env) -> bool {
    match name {
        "cargo fmt" => status_ok(
            cargo_command()
                .args(["fmt", "--all", "--check"])
                .current_dir(root),
        ),
        "cargo clippy" => status_ok(cargo_command().args(clippy_args()).current_dir(root)),
        "rust tests" => RustTests::workspace().run(root, env),
        "rust tests (release build)" => {
            status_ok(cargo_command().args(RELEASE_CLIPPY).current_dir(root))
                && RustTests::release().run(root, env)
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
    let env = nextest::Env::read();
    for &name in STEPS {
        println!("==> {name}");
        if !run_step(name, &root, &web, &env) {
            eprintln!("xtask ci: {name} failed");
            return false;
        }
    }
    println!("xtask ci: all checks passed");
    true
}

/// `cargo xtask real-os`: the `#[ignore]` tests, which change real OS settings. They do nothing
/// without `HUB_TEST_REAL_OS=1`, which is left to the caller.
pub fn run_real_os() -> bool {
    let tests = RustTests::real_os();
    let ok = tests.run(&repo_root(), &nextest::Env::read());
    if !ok {
        eprintln!("xtask real-os: {} failed", tests.name);
    }
    ok
}

#[cfg(test)]
mod tests;
