use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::ci::cargo_command;

/// `.config/nextest.toml` and `.github/workflows/ci.yml` name it too.
pub const NEXTEST_VERSION: &str = "0.9.154";

pub fn installed_version_output() -> Option<String> {
    let out = cargo_command()
        .args(["nextest", "--version"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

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

pub struct Env {
    pub threads: Option<OsString>,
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

    pub fn profile(&self) -> &'static str {
        if self.ci { "ci" } else { "default" }
    }
}

pub fn junit_path(root: &Path, profile: &str) -> PathBuf {
    root.join("target")
        .join("nextest")
        .join(profile)
        .join("junit.xml")
}

#[derive(Debug, PartialEq)]
pub enum Source {
    Half,
    AllOnCi,
    Variable,
}

#[derive(Debug, PartialEq)]
pub struct Threads {
    pub count: usize,
    pub source: Source,
}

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
