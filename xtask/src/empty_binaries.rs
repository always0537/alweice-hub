//! Finds selected test binaries without a test: a feature that is no longer on, or a `cfg`,
//! can leave a file in `tests/` empty, and it would pass without testing anything. The ones that
//! may be empty say so in `crates/<crate>/tests/tags.toml`, a table for each binary:
//!
//! ```toml
//! [user_path]
//! may_be_empty = "cfg(unix): no test on Windows"
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::Path;

use serde_json::Value;

use crate::changes::output_of;
use crate::ci::cargo_command;

/// By crate, the names of files in `tests/`.
type Binaries = BTreeMap<String, Vec<String>>;

/// The binaries of a `tags.toml` that have a reason to be empty; other keys are not looked at.
fn may_be_empty(tags: &str) -> Result<BTreeSet<String>, String> {
    let tags: toml::Table = tags.parse().map_err(|e: toml::de::Error| e.to_string())?;
    Ok(tags
        .into_iter()
        .filter(|(_, tag)| tag.get("may_be_empty").is_some_and(|why| why.is_str()))
        .map(|(binary, _)| binary)
        .collect())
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

fn read_allowed(
    root: &Path,
    binaries: &Binaries,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut allowed = BTreeMap::new();
    for name in binaries.keys() {
        let path = root.join("crates").join(name).join("tests/tags.toml");
        let tags = match std::fs::read_to_string(&path) {
            Ok(tags) => tags,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let names = may_be_empty(&tags).map_err(|e| format!("{}: {e}", path.display()))?;
        allowed.insert(name.clone(), names);
    }
    Ok(allowed)
}

/// Checks `binaries`, which were built with `args`; the error is the lines to print.
pub fn check(root: &Path, args: &[String], binaries: &Binaries) -> Result<(), String> {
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
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

#[cfg(test)]
mod tests;
