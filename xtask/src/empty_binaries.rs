//! Finds selected test binaries without a test: a feature that is no longer on, or a `cfg`,
//! can leave a file in `tests/` empty, and it would pass without testing anything. The ones that
//! may be empty say so with `may_be_empty` in `crates/<crate>/tests/tags.toml` (`tags.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::changes::output_of;
use crate::ci::cargo_command;
use crate::tags::{self, Tags};

/// By crate, the names of files in `tests/`.
type Binaries = BTreeMap<String, Vec<String>>;

/// The binaries of a `tags.toml` that have a reason to be empty.
#[cfg(test)]
fn may_be_empty(tags: &str) -> Result<BTreeSet<String>, String> {
    tags::parse(tags).map(empty_ones)
}

fn empty_ones(tags: Tags) -> BTreeSet<String> {
    tags.into_iter()
        .filter(|(_, tag)| tag.may_be_empty)
        .map(|(binary, _)| binary)
        .collect()
}

/// A line for each of `binaries` that has no test in `list` (what `cargo nextest list
/// --message-format json` prints) and is not in `allowed`.
fn problems(
    list: &str,
    binaries: &Binaries,
    allowed: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Vec<String>, String> {
    let list: Value =
        serde_json::from_str(list).map_err(|e| format!("cargo nextest list: not JSON: {e}"))?;
    let suites = list["rust-suites"]
        .as_object()
        .ok_or("cargo nextest list: rust-suites is missing or not an object")?;
    let mut problems = Vec::new();
    for (name, tests) in binaries {
        for test in tests {
            let id = format!("{name}::{test}");
            // `#[ignore]` tests are in it too.
            let has_tests = suites
                .get(&id)
                .and_then(|suite| suite["testcases"].as_object())
                .is_some_and(|cases| !cases.is_empty());
            if !has_tests && !allowed.get(name).is_some_and(|names| names.contains(test)) {
                problems.push(format!(
                    "{id}: no tests (list it in crates/{name}/tests/tags.toml if that is right)"
                ));
            }
        }
    }
    Ok(problems)
}

/// The ids of `binaries` whose tests in `list` are all `#[ignore]`.
fn only_ignored(list: &str, binaries: &Binaries) -> Result<BTreeSet<String>, String> {
    let list: Value =
        serde_json::from_str(list).map_err(|e| format!("cargo nextest list: not JSON: {e}"))?;
    Ok(binaries
        .iter()
        .flat_map(|(name, tests)| tests.iter().map(move |test| format!("{name}::{test}")))
        .filter(|id| {
            list["rust-suites"][id]["testcases"]
                .as_object()
                .is_some_and(|cases| cases.values().all(|case| case["ignored"] == true))
        })
        .collect())
}

fn read_allowed(
    root: &Path,
    binaries: &Binaries,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut allowed = BTreeMap::new();
    for name in binaries.keys() {
        allowed.insert(name.clone(), empty_ones(tags::read(root, name)?));
    }
    Ok(allowed)
}

/// Checks `binaries`, which were built with `args`; the error is the lines to print. Returns the
/// ids of the ones whose tests are all `#[ignore]`.
pub fn check(
    root: &Path,
    args: &[String],
    binaries: &Binaries,
) -> Result<BTreeSet<String>, String> {
    let list = output_of(
        "cargo nextest list",
        cargo_command()
            .args(["nextest", "list"])
            .args(args)
            .args(["--message-format", "json"])
            .current_dir(root),
    )?;
    let problems = problems(&list, binaries, &read_allowed(root, binaries)?)?;
    if problems.is_empty() {
        only_ignored(&list, binaries)
    } else {
        Err(problems.join("\n"))
    }
}

#[cfg(test)]
mod tests;
