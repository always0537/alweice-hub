//! `cargo xtask ci`: every check CI runs, in order; stops at the first failure. The tests are only
//! the ones the changes affect (`changes.rs`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::changes::{self, Rust, Selection, Vitest};
use crate::junit::{self, Counts, TestCase};
use crate::{e2e_report, kinds, nextest, platform, repo_root, rust_report};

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

/// What a step does with a selection.
#[derive(Debug, PartialEq)]
enum Plan {
    Skip,
    /// `filterset` is nextest's `-E`; without one every test of the step runs.
    Run {
        filterset: Option<String>,
    },
}

/// The nextest filterset for the tests of `crates`.
fn packages(crates: &[String]) -> String {
    let packages: Vec<_> = crates.iter().map(|c| format!("package({c})")).collect();
    packages.join(" | ")
}

/// Where the report of a step that runs Rust tests goes.
struct ReportTo {
    env: e2e_report::Env,
    /// `GITHUB_STEP_SUMMARY`.
    summary: Option<PathBuf>,
}

impl ReportTo {
    fn read() -> ReportTo {
        ReportTo {
            env: e2e_report::Env {
                github_actions: std::env::var("GITHUB_ACTIONS").ok(),
                runner_os: std::env::var("RUNNER_OS").ok(),
                os: std::env::consts::OS,
            },
            summary: std::env::var_os("GITHUB_STEP_SUMMARY")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// What `run` returns, and how many milliseconds it took by the clock `now`.
fn timed<T>(now: impl Fn() -> Instant, run: impl FnOnce() -> T) -> (T, u64) {
    let start = now();
    let result = run();
    let ms = now().duration_since(start).as_millis();
    (result, u64::try_from(ms).unwrap_or(u64::MAX))
}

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
            name: rust_report::WORKSPACE,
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
            name: rust_report::REAL_OS,
            args: workspace_test_args(),
            real_os: true,
        }
    }

    fn plan(&self, selection: &Selection) -> Plan {
        let everything = Plan::Run { filterset: None };
        if self.real_os && !selection.real_os {
            return Plan::Skip;
        }
        match &selection.rust {
            Rust::None => Plan::Skip,
            Rust::All => everything,
            // Already one test file of one package.
            Rust::Crates(crates) if self.args == RELEASE_TEST => {
                if crates.iter().any(|c| c == "hub-client") {
                    everything
                } else {
                    Plan::Skip
                }
            }
            Rust::Crates(crates) => Plan::Run {
                filterset: Some(packages(crates)),
            },
        }
    }

    /// The same whatever is selected: building only some packages would unify features
    /// differently and miss the cache `cargo xtask warm` fills.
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

    fn selected_run_args(
        &self,
        threads: usize,
        env: &nextest::Env,
        filterset: Option<&str>,
    ) -> Vec<String> {
        let mut args = self.run_args(threads, env);
        if let Some(filterset) = filterset {
            args.extend(["-E", filterset].map(String::from));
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

    /// A step that was to run tests and ran none has failed; the error is the line to print.
    fn ran_any(&self, counts: Counts) -> Result<(), String> {
        if counts.passed + counts.failed == 0 {
            return Err(format!("{}: no test ran", self.name));
        }
        Ok(())
    }

    fn run(
        &self,
        root: &Path,
        env: &nextest::Env,
        report_to: &ReportTo,
        selection: &Selection,
    ) -> bool {
        match self.plan(selection) {
            Plan::Skip => {
                println!("{}: none selected", self.name);
                rust_report::not_run(self.name, &report_to.env, report_to.summary.as_deref());
                true
            }
            Plan::Run { filterset } => self
                .try_run(root, env, report_to, filterset.as_deref(), selection.all)
                .unwrap_or_else(|message| {
                    eprintln!("{message}");
                    false
                }),
        }
    }

    /// Whether every test passed; the error is the line to print.
    fn try_run(
        &self,
        root: &Path,
        env: &nextest::Env,
        report_to: &ReportTo,
        filterset: Option<&str>,
        all: bool,
    ) -> Result<bool, String> {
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
        let (ok, ms) = timed(Instant::now, || {
            status_ok(
                cargo_command()
                    .args(self.selected_run_args(threads.count, env, filterset))
                    .current_dir(root),
            )
        });
        let cases = self.read_report(&report)?;
        let counts = junit::counts(&cases);
        println!("{}", self.counts_line(counts));
        let run = rust_report::Run {
            step: self.name,
            cases: &cases,
            ms,
            complete: ok,
            all,
        };
        rust_report::show(&run, &report_to.env, report_to.summary.as_deref());
        self.ran_any(counts)?;
        Ok(ok)
    }
}

/// The arguments for `npx`; `None` when nothing is selected.
fn vitest_args(selected: &Vitest, report: &Path) -> Option<Vec<String>> {
    let mut args = vec!["vitest".to_string()];
    match selected {
        Vitest::None => return None,
        Vitest::All => args.push("run".to_string()),
        Vitest::Files(files) => {
            args.push("related".to_string());
            args.extend(files.iter().cloned());
            args.extend(["--run", "--passWithNoTests"].map(String::from));
        }
    }
    args.extend(["--reporter=default", "--reporter=json"].map(String::from));
    args.push(format!("--outputFile={}", report.display()));
    Some(args)
}

/// The line for a vitest run that succeeded with `total` tests; the error is the line for a
/// failed step.
fn vitest_line(selected: &Vitest, total: u64) -> Result<String, String> {
    match (selected, total) {
        (Vitest::Files(_), 0) => {
            Ok("vitest: none selected (no test imports the changed files)".to_string())
        }
        (_, 0) => Err("vitest ran 0 tests".to_string()),
        _ => Ok(format!("vitest: {total} tests")),
    }
}

fn vitest(root: &Path, web: &Path, selection: &Selection) -> bool {
    let report = root.join("target").join("vitest-report.json");
    let Some(args) = vitest_args(&selection.vitest, &report) else {
        println!("vitest: none selected");
        return true;
    };
    let _ = std::fs::remove_file(&report);
    let ok = status_ok(Command::new(npm_program("npx")).args(args).current_dir(web));
    if !ok {
        return false;
    }
    let total = std::fs::read_to_string(&report)
        .ok()
        .and_then(|json| count_vitest_total(&json))
        .unwrap_or(0);
    match vitest_line(&selection.vitest, total) {
        Ok(line) => {
            println!("{line}");
            true
        }
        Err(line) => {
            eprintln!("{line}");
            false
        }
    }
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

fn run_step(
    name: &str,
    root: &Path,
    web: &Path,
    env: &nextest::Env,
    report_to: &ReportTo,
    selection: &Selection,
) -> bool {
    match name {
        "cargo fmt" => status_ok(
            cargo_command()
                .args(["fmt", "--all", "--check"])
                .current_dir(root),
        ),
        "cargo clippy" => status_ok(cargo_command().args(clippy_args()).current_dir(root)),
        "rust tests" => RustTests::workspace().run(root, env, report_to, selection),
        "rust tests (release build)" => {
            status_ok(cargo_command().args(RELEASE_CLIPPY).current_dir(root))
                && RustTests::release().run(root, env, report_to, selection)
        }
        "check-platform" => platform::run(),
        "check-kinds" => kinds::run_kinds(),
        "check-cli-core" => kinds::run_cli_core(),
        "check-versions" => crate::version::run_check_versions(),
        "check-workflows" => crate::workflows::run(),
        "check-e2e-imports" => crate::e2e_imports::run(),
        "npm ci" => npm(web, &["ci"]),
        "npm run build" => npm(web, &["run", "build"]),
        "vitest" => vitest(root, web, selection),
        _ => unreachable!("unknown step {name}"),
    }
}

/// `cargo xtask ci`; `all` is `--all`.
pub fn run(all: bool) -> bool {
    let root = repo_root();
    let web = root.join("web");
    let env = nextest::Env::read();
    let report_to = ReportTo::read();
    let selection = changes::read(&root, all);
    println!("{}", selection.reasons);
    for &name in STEPS {
        println!("==> {name}");
        if !run_step(name, &root, &web, &env, &report_to, &selection) {
            eprintln!("xtask ci: {name} failed");
            return false;
        }
    }
    println!("xtask ci: all checks passed");
    true
}

/// `cargo xtask real-os`: the `#[ignore]` tests, which change real OS settings. They do nothing
/// without `HUB_TEST_REAL_OS=1`, which is left to the caller. `all` is `--all`.
pub fn run_real_os(all: bool) -> bool {
    let root = repo_root();
    let selection = changes::read(&root, all);
    println!("{}", selection.reasons);
    let tests = RustTests::real_os();
    let ok = tests.run(&root, &nextest::Env::read(), &ReportTo::read(), &selection);
    if !ok {
        eprintln!("xtask real-os: {} failed", tests.name);
    }
    ok
}

#[cfg(test)]
mod tests;
