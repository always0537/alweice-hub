use std::collections::BTreeSet;

use crate::changes::Workspace;
use crate::ci::{cargo_command, status_ok};
use crate::repo_root;

/// The one version used here and on CI: another one may write the workspace-hack differently.
/// `.github/workflows/ci.yml` names it too.
pub const HAKARI_VERSION: &str = "0.9.39";

const RELEASE_FEATURES: &str = "xtask/release-features.txt";

pub(crate) const TEST_ONLY: &[&str] = &["fake", "test-hooks", "testing"];

#[derive(Debug, PartialEq)]
enum Installed {
    Yes,
    Skip(String),
}

fn check_installed(output: Option<&str>, ci: bool) -> Result<Installed, String> {
    let install =
        format!("install it with: cargo install cargo-hakari --locked --version {HAKARI_VERSION}");
    let Some(output) = output else {
        return if ci {
            Err(format!(
                "check-hakari: cargo-hakari is not installed; {install}"
            ))
        } else {
            Ok(Installed::Skip(
                "check-hakari: cargo-hakari is not installed, skipped (CI checks it)".to_string(),
            ))
        };
    };
    let found = output.trim();
    if found.strip_prefix("cargo-hakari ") == Some(HAKARI_VERSION) {
        Ok(Installed::Yes)
    } else {
        Err(format!(
            "check-hakari: {found:?} found, {HAKARI_VERSION} needed; {install}"
        ))
    }
}

fn installed_version_output() -> Option<String> {
    let out = cargo_command()
        .args(["hakari", "--version"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn run(ci: bool) -> bool {
    match check_installed(installed_version_output().as_deref(), ci) {
        Ok(Installed::Yes) => {}
        Ok(Installed::Skip(line)) => {
            println!("{line}");
            return true;
        }
        Err(line) => {
            eprintln!("{line}");
            return false;
        }
    }
    let root = repo_root();
    // Both exit with 1 when there is something to change, after printing it.
    let up_to_date = [&["generate", "--diff"], &["manage-deps", "--dry-run"]]
        .map(|args| status_ok(cargo_command().arg("hakari").args(args).current_dir(&root)));
    if up_to_date.contains(&false) {
        eprintln!(
            "check-hakari: the workspace-hack is out of date; run cargo hakari generate and cargo \
             hakari manage-deps"
        );
        return false;
    }
    println!("check-hakari: ok");
    true
}

type Features = BTreeSet<(String, String)>;

/// A line is `<package> v<version> [(<source or proc-macro>)] [<feature>,...]`.
fn tree_features(tree: &str) -> Features {
    let mut found = Features::new();
    for line in tree.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(package), Some(_version), Some(rest)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // A path may have spaces.
        let features = rest.rsplit_once(')').map_or(rest, |(_, after)| after);
        for feature in features.trim().split(',').filter(|f| !f.is_empty()) {
            found.insert((package.to_string(), feature.to_string()));
        }
    }
    found
}

fn listed_features(list: &str) -> Result<Features, String> {
    list.lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(|line| match line.split_once(' ') {
            Some((package, feature)) if !feature.contains(' ') => {
                Ok((package.to_string(), feature.to_string()))
            }
            _ => Err(format!(
                "{RELEASE_FEATURES}: not <package> <feature>: {line}"
            )),
        })
        .collect()
}

fn release_problems(tree: &str, list: &str, members: &BTreeSet<&str>) -> Vec<String> {
    let listed = match listed_features(list) {
        Ok(listed) => listed,
        Err(problem) => return vec![problem],
    };
    let (own, third_party): (Features, Features) = tree_features(tree)
        .into_iter()
        .partition(|(package, _)| members.contains(package.as_str()));
    let mut problems: Vec<String> = own
        .iter()
        .filter(|(_, feature)| TEST_ONLY.contains(&feature.as_str()))
        .map(|(package, feature)| {
            format!("{package} {feature}: a feature for tests is on in the release build")
        })
        .collect();
    for (package, feature) in third_party.difference(&listed) {
        problems.push(format!(
            "{package} {feature}: in the release build, not in {RELEASE_FEATURES}"
        ));
    }
    for (package, feature) in listed.difference(&third_party) {
        problems.push(format!(
            "{package} {feature}: in {RELEASE_FEATURES}, not in the release build"
        ));
    }
    problems
}

/// Without `-e normal,build` the features of dev-dependencies would count too.
fn release_tree() -> Result<String, String> {
    crate::changes::output_of(
        "cargo tree",
        cargo_command()
            .args(["tree", "-p", "hub-cli", "-e", "normal,build"])
            .args(["--target", "all", "-f", "{p} {f}"])
            .args(["--prefix", "none", "--no-dedupe"])
            .current_dir(repo_root()),
    )
}

fn read_release_problems() -> Result<Vec<String>, String> {
    let root = repo_root();
    let list = std::fs::read_to_string(root.join(RELEASE_FEATURES))
        .map_err(|e| format!("cannot read {RELEASE_FEATURES}: {e}"))?;
    let workspace = Workspace::read(&root)?;
    Ok(release_problems(
        &release_tree()?,
        &list,
        &workspace.names().collect(),
    ))
}

pub fn run_release_features() -> bool {
    let problems = read_release_problems().unwrap_or_else(|e| vec![e]);
    for problem in &problems {
        eprintln!("check-release-features: {problem}");
    }
    if problems.is_empty() {
        println!("check-release-features: ok");
    }
    problems.is_empty()
}

#[cfg(test)]
mod tests;
