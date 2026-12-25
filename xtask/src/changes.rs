//! Which tests the files changed since a base commit affect. When in doubt it selects more: a
//! test left out here is only found out by the full run before a release.

use std::collections::BTreeSet;

use serde_json::Value;

/// The tests to run, and why.
#[derive(Debug, PartialEq)]
pub struct Selection {
    pub rust: Rust,
    pub vitest: Vitest,
    pub e2e: bool,
    pub real_os: bool,
    /// Everything runs without looking at what each change affects. False when the changes
    /// happen to select every crate.
    pub all: bool,
    /// The line to print.
    pub reasons: String,
}

#[derive(Debug, PartialEq)]
pub enum Rust {
    All,
    None,
    /// Package names, sorted; never empty.
    Crates(Vec<String>),
}

#[derive(Debug, PartialEq)]
pub enum Vitest {
    All,
    None,
    /// Changed files, relative to `web/`, sorted; never empty.
    Files(Vec<String>),
}

impl Selection {
    pub fn everything(why: &str) -> Selection {
        Selection {
            rust: Rust::All,
            vitest: Vitest::All,
            e2e: true,
            real_os: true,
            all: true,
            reasons: format!("testing everything: {why}"),
        }
    }
}

struct Package {
    name: String,
    /// Relative to the repo root, with `/`.
    folder: String,
    /// The workspace packages it depends on, dev- and build-dependencies too.
    uses: BTreeSet<String>,
}

pub struct Workspace {
    packages: Vec<Package>,
}

impl Workspace {
    /// Reads what `cargo metadata --format-version 1 --no-deps` prints for the repo at `root`;
    /// the error names the field that cannot be read.
    pub fn parse(json: &str, root: &str) -> Result<Workspace, String> {
        let value: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
        let members = array(&value, "workspace_members", "")?;
        let packages: Vec<(String, &Value)> = array(&value, "packages", "")?
            .iter()
            .enumerate()
            .map(|(i, package)| (format!("packages[{i}]."), package))
            .filter(|(_, package)| members.contains(&package["id"]))
            .collect();
        let names = packages
            .iter()
            .map(|(at, package)| string(package, "name", at))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let packages = packages
            .iter()
            .map(|(at, package)| {
                let manifest = string(package, "manifest_path", at)?;
                let uses = array(package, "dependencies", at)?
                    .iter()
                    .filter(|dependency| dependency["path"].is_string())
                    .filter_map(|dependency| dependency["name"].as_str())
                    .filter(|name| names.contains(name))
                    .map(String::from)
                    .collect();
                Ok(Package {
                    name: string(package, "name", at)?.to_string(),
                    folder: package_folder(manifest, root)
                        .ok_or_else(|| format!("{at}manifest_path is not in {root}: {manifest}"))?,
                    uses,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Workspace { packages })
    }

    /// The package whose folder is `crates/<folder>` for a path under it.
    fn package_in_crates(&self, path: &str) -> Option<&Package> {
        let (folder, _) = path.strip_prefix("crates/")?.split_once('/')?;
        self.packages
            .iter()
            .find(|p| p.folder.strip_prefix("crates/") == Some(folder))
    }

    /// `changed` and every package that depends on one of them, directly or not.
    fn with_dependents(&self, changed: &BTreeSet<String>) -> BTreeSet<String> {
        let mut found = changed.clone();
        loop {
            let more: Vec<_> = self
                .packages
                .iter()
                .filter(|p| !found.contains(&p.name) && !p.uses.is_disjoint(&found))
                .map(|p| p.name.clone())
                .collect();
            if more.is_empty() {
                return found;
            }
            found.extend(more);
        }
    }
}

fn array<'a>(value: &'a Value, field: &str, at: &str) -> Result<&'a Vec<Value>, String> {
    value[field]
        .as_array()
        .ok_or_else(|| format!("{at}{field} is missing or not a list"))
}

fn string<'a>(value: &'a Value, field: &str, at: &str) -> Result<&'a str, String> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("{at}{field} is missing or not text"))
}

/// The folder of `manifest` relative to `root`, with `/`; on Windows cargo writes `\`.
fn package_folder(manifest: &str, root: &str) -> Option<String> {
    let manifest = manifest.replace('\\', "/");
    let root = root.replace('\\', "/");
    manifest
        .strip_prefix(root.trim_end_matches('/'))?
        .strip_prefix('/')?
        .strip_suffix("/Cargo.toml")
        .map(String::from)
}

/// What a changed path is.
enum Class<'a> {
    E2e,
    /// Every vitest test: a setting, or a file tests read with `fs`, which `vitest related` does
    /// not follow.
    WebAll,
    /// The path relative to `web/`.
    Web(&'a str),
    Crate(&'a Package),
    Shared,
    Docs,
    Unclassified,
}

/// The first line that fits decides.
fn classify<'a>(path: &'a str, workspace: &'a Workspace) -> Class<'a> {
    if let Some(web) = path.strip_prefix("web/") {
        return if web.starts_with("e2e/") {
            Class::E2e
        } else if is_web_setting(web)
            || web == "index.html"
            || web.starts_with("public/")
            || (web.starts_with("src/") && web.ends_with(".css"))
        {
            Class::WebAll
        } else {
            Class::Web(web)
        };
    }
    const SHARED_FILES: &[&str] = &["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"];
    const SHARED_FOLDERS: &[&str] = &[".cargo/", ".config/", ".github/", "xtask/"];
    if let Some(package) = workspace.package_in_crates(path) {
        Class::Crate(package)
    } else if SHARED_FILES.contains(&path) || SHARED_FOLDERS.iter().any(|f| path.starts_with(f)) {
        Class::Shared
    } else if path.starts_with("docs/")
        || path.starts_with("prd/")
        // An xtask test reads the README.
        || (path.ends_with(".md") && path != "README.md")
    {
        Class::Docs
    } else {
        Class::Unclassified
    }
}

/// `package*.json`, `vite*.config.*` (so `vitest*.config.*` too) and `tsconfig*.json`.
fn is_web_setting(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    (name.ends_with(".json") && (name.starts_with("package") || name.starts_with("tsconfig")))
        || (name.starts_with("vite") && name.contains(".config."))
}

enum Reader {
    /// Only this package, not the ones that depend on it.
    Crate(&'static str),
    /// A test file, relative to `web/`.
    Vitest(&'static str),
}

/// Tests that read a file of another folder, which neither the crates' dependencies nor
/// `vitest related` show: the start of the path, and who else reads it.
const READ_ELSEWHERE: &[(&str, Reader)] = &[
    // include_str! in crates/hub-agent/src/registry/tests.rs
    ("crates/hub-core/migrations/", Reader::Crate("hub-agent")),
    (
        "crates/hub-core/src/pictures/frame.js",
        Reader::Vitest("tests/picture-frame.test.ts"),
    ),
    // The version, in xtask/src/version.rs and xtask/src/release/tests.rs
    ("web/package.json", Reader::Crate("xtask")),
];

/// The tests that `changed` (paths relative to the repo root, with `/`) affects. `base_label` is
/// what they were compared with; `exists` tells whether a path is still in the working folder.
pub fn select(
    changed: &[String],
    workspace: &Workspace,
    base_label: &str,
    exists: impl Fn(&str) -> bool,
) -> Selection {
    let changed: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    if changed.is_empty() {
        return Selection {
            rust: Rust::None,
            vitest: Vitest::None,
            e2e: false,
            real_os: false,
            all: false,
            reasons: format!("no changes since {base_label}"),
        };
    }

    let mut scopes = BTreeSet::new();
    let mut changed_crates = BTreeSet::new();
    let mut also_crates = BTreeSet::new();
    let mut files = BTreeSet::new();
    let mut all_vitest = false;
    let mut e2e = false;
    let mut for_everything = Vec::new();
    for &path in &changed {
        match classify(path, workspace) {
            Class::E2e => {
                scopes.insert("web/e2e");
                e2e = true;
            }
            Class::WebAll => {
                scopes.insert("web");
                all_vitest = true;
                e2e = true;
            }
            Class::Web(file) => {
                scopes.insert("web");
                // `vitest related` cannot find what imported a file that is gone.
                if exists(path) {
                    files.insert(file.to_string());
                } else {
                    all_vitest = true;
                }
                e2e = true;
            }
            Class::Crate(package) => {
                scopes.insert(&package.folder);
                changed_crates.insert(package.name.clone());
            }
            Class::Docs => {
                scopes.insert("docs");
            }
            Class::Shared => for_everything.push(format!("{path} (shared settings)")),
            Class::Unclassified => for_everything.push(format!("{path} (not classified)")),
        }
        for (start, reader) in READ_ELSEWHERE {
            if path.starts_with(start) {
                match reader {
                    Reader::Crate(name) => {
                        also_crates.insert(name.to_string());
                    }
                    Reader::Vitest(file) => {
                        files.insert(file.to_string());
                    }
                }
            }
        }
    }
    if let Some((first, others)) = for_everything.split_first() {
        let more = match others.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        return Selection::everything(&format!("changed {first}{more}"));
    }

    let mut crates = workspace.with_dependents(&changed_crates);
    crates.extend(also_crates);
    let has = |name: &str| crates.contains(name);
    let e2e = e2e || has("hub-cli");
    // The crates with `#[ignore]` tests that change real OS settings.
    let real_os = has("hub-cli") || has("hub-platform");
    let vitest = if all_vitest {
        Vitest::All
    } else if files.is_empty() {
        Vitest::None
    } else {
        Vitest::Files(files.into_iter().collect())
    };
    let reasons = reasons(&scopes, &changed_crates, &crates, &vitest, e2e, real_os);
    Selection {
        rust: if crates.is_empty() {
            Rust::None
        } else {
            Rust::Crates(crates.into_iter().collect())
        },
        vitest,
        e2e,
        real_os,
        all: false,
        reasons,
    }
}

fn reasons(
    scopes: &BTreeSet<&str>,
    changed_crates: &BTreeSet<String>,
    crates: &BTreeSet<String>,
    vitest: &Vitest,
    e2e: bool,
    real_os: bool,
) -> String {
    let join = |names: &mut dyn Iterator<Item = &str>| names.collect::<Vec<_>>().join(", ");
    let scopes = join(&mut scopes.iter().copied());
    let mut testing = Vec::new();
    let mut skipping = Vec::new();
    if crates.is_empty() {
        skipping.push("rust tests");
    }
    if !changed_crates.is_empty() {
        testing.push(join(&mut changed_crates.iter().map(String::as_str)));
    }
    let others = join(&mut crates.difference(changed_crates).map(String::as_str));
    if !others.is_empty() {
        testing.push(format!("{others} (depend on it)"));
    }
    match vitest {
        Vitest::All => testing.push("all vitest".to_string()),
        Vitest::Files(files) => testing.push(format!("vitest ({} files)", files.len())),
        Vitest::None => skipping.push("vitest"),
    }
    for (selected, name) in [(e2e, "e2e"), (real_os, "real OS")] {
        if selected {
            testing.push(name.to_string());
        } else {
            skipping.push(name);
        }
    }
    if testing.is_empty() {
        return format!("changed: {scopes} → no tests");
    }
    let mut line = format!("changed: {scopes} → testing {}", testing.join(", "));
    if !skipping.is_empty() {
        line += &format!("; skipping {}", skipping.join(", "));
    }
    line
}

#[cfg(test)]
mod tests;
