//! cargo-nextest, which runs the Rust tests: the version needed, and how many tests run at once.
//! Everything that depends on the environment is an argument, so the tests never change theirs.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::ci::cargo_command;

/// The one version used here and on CI, so that both print and report the same way.
/// `.config/nextest.toml` and `.github/workflows/ci.yml` name it too.
pub const NEXTEST_VERSION: &str = "0.9.154";

/// What `cargo nextest --version` prints; `None` when it cannot run or fails.
pub fn installed_version_output() -> Option<String> {
    let out = cargo_command()
        .args(["nextest", "--version"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether `output` (from `installed_version_output`) names `NEXTEST_VERSION`; the error is the
/// line to print.
pub fn check_version(output: Option<&str>) -> Result<(), String> {
    let install = format!(
        "install it with: cargo install cargo-nextest --locked --version {NEXTEST_VERSION}"
    );
    let found = output.and_then(|text| {
        let mut words = text.lines().next()?.split_whitespace();
        (words.next()? == "cargo-nextest").then_some(())?;
        words
            .next()
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    });
    match found {
        None => Err(format!("cargo-nextest is not installed; {install}")),
        Some(NEXTEST_VERSION) => Ok(()),
        Some(other) => Err(format!(
            "cargo-nextest {other} found, {NEXTEST_VERSION} needed; {install}"
        )),
    }
}

/// What decides how many tests run at once, read once by `cargo xtask ci` and `real-os`.
pub struct Env {
    /// `HUB_TEST_THREADS`, also when it is empty.
    pub threads: Option<OsString>,
    /// Logical processors.
    pub processors: usize,
    pub ci: bool,
}

impl Env {
    pub fn read() -> Env {
        Env {
            threads: std::env::var_os("HUB_TEST_THREADS"),
            processors: std::thread::available_parallelism().map_or(1, |n| n.get()),
            ci: std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| v == "true"),
        }
    }

    /// The nextest profile in `.config/nextest.toml`.
    pub fn profile(&self) -> &'static str {
        if self.ci { "ci" } else { "default" }
    }
}

/// Where nextest writes the report of a run with `profile`; the next run overwrites it.
pub fn junit_path(root: &Path, profile: &str) -> PathBuf {
    root.join("target")
        .join("nextest")
        .join(profile)
        .join("junit.xml")
}

#[derive(Debug, PartialEq)]
pub enum Source {
    /// Not on CI: the other half stays free for whoever is using the computer.
    Half,
    AllOnCi,
    Variable,
}

#[derive(Debug, PartialEq)]
pub struct Threads {
    pub count: usize,
    pub source: Source,
}

/// How many tests run at once; the error is the line to print.
pub fn threads(env: &Env) -> Result<Threads, String> {
    let n = env.processors;
    let (count, source) = match &env.threads {
        Some(value) => (parse_threads(value, n)?, Source::Variable),
        None if env.ci => (n, Source::AllOnCi),
        None => ((n / 2).max(1), Source::Half),
    };
    Ok(Threads { count, source })
}

fn parse_threads(value: &OsStr, max: usize) -> Result<usize, String> {
    value
        .to_str()
        // `parse` also takes a leading `+`.
        .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| {
            format!(
                "HUB_TEST_THREADS={}: must be a whole number from 1 to {max}",
                value.to_string_lossy()
            )
        })
}

/// The line a step starts with.
pub fn threads_line(step: &str, threads: &Threads, processors: usize) -> String {
    let count = threads.count;
    let why = match threads.source {
        Source::Half => {
            format!("half of {processors} logical processors; set HUB_TEST_THREADS to change")
        }
        Source::AllOnCi => {
            format!("all {processors} logical processors on CI; set HUB_TEST_THREADS to change")
        }
        Source::Variable => format!("HUB_TEST_THREADS={count}"),
    };
    format!("{step}: {count} at a time ({why})")
}

#[cfg(test)]
mod tests;
