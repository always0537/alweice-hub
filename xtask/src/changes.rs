//! Which tests the files changed since a base commit affect. When in doubt it selects more: a
//! test left out here is only found out by the full run before a release.
//!
//! For each crate a selection says whether all of its tests or only some of its test binaries run;
//! `ci.rs` builds only those.
//!
//! `read` finds what changed: it reads the environment and runs git and cargo. The rules only
//! take arguments.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::ci::cargo_command;
use crate::repo_root;
use crate::tags::{self, Tag, Tags};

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
    /// The packages `rust` names are in; empty when everything runs.
    pub workspace: Workspace,
}

#[derive(Debug, PartialEq)]
pub enum Rust {
    All,
    None,
    /// By package name; never empty.
    Crates(BTreeMap<String, Pick>),
}

/// Which tests of a package.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    All,
    /// Only these integration tests (`tests/<name>.rs`), sorted; never empty.
    Binaries(Vec<String>),
    /// Its unit tests, and these integration tests, sorted.
    UnitTestsAnd(Vec<String>),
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
            workspace: Workspace::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Package {
    name: String,
    /// Relative to the repo root, with `/`.
    folder: String,
    /// The workspace packages it depends on, dev- and build-dependencies too.
    uses: BTreeSet<String>,
    /// The names of its integration tests, sorted.
    tests: Vec<String>,
    has_lib: bool,
    has_bin: bool,
    features: BTreeSet<String>,
    /// Empty until [`Workspace::with_tags`].
    tags: Tags,
}

#[derive(Clone, Debug, Default, PartialEq)]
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
                let mut tests = target_names(package, "test");
                tests.sort_unstable();
                Ok(Package {
                    name: string(package, "name", at)?.to_string(),
                    folder: package_folder(manifest, root)
                        .ok_or_else(|| format!("{at}manifest_path is not in {root}: {manifest}"))?,
                    uses,
                    tests,
                    has_lib: !target_names(package, "lib").is_empty(),
                    has_bin: !target_names(package, "bin").is_empty(),
                    features: package["features"]
                        .as_object()
                        .map(|features| features.keys().cloned().collect())
                        .unwrap_or_default(),
                    tags: Tags::new(),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Workspace { packages })
    }

    /// The workspace at `root` with the tags of its tests; the error names what failed.
    pub fn read(root: &Path) -> Result<Workspace, String> {
        let metadata = output_of(
            "cargo metadata",
            cargo_command()
                .args(["metadata", "--format-version", "1", "--no-deps"])
                .current_dir(root),
        )?;
        Workspace::parse(&metadata, &root.to_string_lossy())
            .map_err(|e| format!("cargo metadata failed: {e}"))?
            .with_tags(|name| tags::read(root, name))
    }

    /// With what `tags` gives for each package.
    pub fn with_tags(
        mut self,
        tags: impl Fn(&str) -> Result<Tags, String>,
    ) -> Result<Workspace, String> {
        for package in &mut self.packages {
            package.tags = tags(&package.name)?;
        }
        Ok(self)
    }

    /// What the `tags.toml` of the package `name` says, also about tests that do not exist.
    pub fn tags_of(&self, name: &str) -> impl Iterator<Item = (&str, &Tag)> {
        self.package(name)
            .into_iter()
            .flat_map(|p| p.tags.iter().map(|(test, tag)| (test.as_str(), tag)))
    }

    /// The tests of the package `name` whose tag `fits`, sorted.
    fn tagged(&self, name: &str, fits: impl Fn(&Tag) -> bool) -> BTreeSet<String> {
        let tests = self.tests_of(name);
        self.tags_of(name)
            .filter(|(test, tag)| fits(tag) && tests.iter().any(|t| t == test))
            .map(|(test, _)| test.to_string())
            .collect()
    }

    /// Whether `test` of the package `name` runs the built `alweice-hub`.
    pub fn runs_the_executable(&self, name: &str, test: &str) -> bool {
        self.tags_of(name)
            .any(|(tagged, tag)| tagged == test && tag.runs_the_executable)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.packages.iter().map(|p| p.name.as_str())
    }

    fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.name == name)
    }

    /// The names of the integration tests of the package `name`, sorted.
    pub fn tests_of(&self, name: &str) -> &[String] {
        self.package(name).map_or(&[], |p| &p.tests)
    }

    pub fn has_lib(&self, name: &str) -> bool {
        self.package(name).is_some_and(|p| p.has_lib)
    }

    pub fn has_feature(&self, name: &str, feature: &str) -> bool {
        self.package(name)
            .is_some_and(|p| p.features.contains(feature))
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

/// The targets of a package of `cargo metadata` that are of `kind`.
fn target_names(package: &Value, kind: &str) -> Vec<String> {
    package["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == kind))
        })
        .filter_map(|target| target["name"].as_str())
        .map(String::from)
        .collect()
}

pub(crate) fn array<'a>(value: &'a Value, field: &str, at: &str) -> Result<&'a Vec<Value>, String> {
    value[field]
        .as_array()
        .ok_or_else(|| format!("{at}{field} is missing or not a list"))
}

pub(crate) fn string<'a>(value: &'a Value, field: &str, at: &str) -> Result<&'a str, String> {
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
    (
        "crates/hub-sessions/src/pictures/frame.js",
        Reader::Vitest("tests/picture-frame.test.ts"),
    ),
    // The version, in xtask/src/version.rs and xtask/src/release/tests.rs
    ("web/package.json", Reader::Crate("xtask")),
];

/// They put every part together, so their tests run by their tags, not by what the crates depend
/// on (ADR-66-5).
pub(crate) const ASSEMBLY: &[&str] = &["hub-core", "hub-cli"];

/// Nearly every crate uses these, so a change to one selects everything.
const BASE_CRATES: &[&str] = &["hub-base", "hub-mask", "workspace-hack"];

/// Not part of what is released, so a change to them affects neither `basic` nor the e2e tests.
const NOT_PRODUCT: &[&str] = &["xtask", "workspace-hack"];

/// What starts, installs and updates the executable: the real OS tests are about these.
const REAL_OS_READERS: &[&str] = &["hub-cli", "hub-client", "hub-core", "hub-platform"];

/// The test of hub-core that every change to the product runs, with its unit tests: those look at
/// the upgrades and the path rules of all parts together.
const BASIC: &str = "basic";

/// What a changed file of a crate in `ASSEMBLY` is.
enum AssemblyFile<'a> {
    /// Only this integration test.
    Test(&'a str),
    Tags,
    /// Anything else, for all of the crate's tests.
    Crate,
}

fn assembly_file<'a>(path: &'a str, package: &Package) -> AssemblyFile<'a> {
    let in_tests = path
        .strip_prefix(package.folder.as_str())
        .and_then(|path| path.strip_prefix("/tests/"));
    let Some(in_tests) = in_tests else {
        return AssemblyFile::Crate;
    };
    if in_tests == "tags.toml" {
        return AssemblyFile::Tags;
    }
    let name = match in_tests.split_once('/') {
        Some((folder, _)) => Some(folder),
        None => in_tests.strip_suffix(".rs"),
    };
    match name {
        Some(name) if package.tests.iter().any(|test| test == name) => AssemblyFile::Test(name),
        _ => AssemblyFile::Crate,
    }
}

/// By crate of `ASSEMBLY`, the tests whose tag is not the one of the base.
type ChangedTags = BTreeMap<String, BTreeSet<String>>;

fn changed_tags(before: &Tags, now: &Tags) -> BTreeSet<String> {
    before
        .keys()
        .chain(now.keys())
        .filter(|test| before.get(*test) != now.get(*test))
        .cloned()
        .collect()
}

/// The tests that `changed` (paths relative to the repo root, with `/`) affects. `base_label` is
/// what they were compared with; `exists` tells whether a path is still in the working folder.
pub fn select(
    changed: &[String],
    workspace: &Workspace,
    changed_tags: &ChangedTags,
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
            workspace: workspace.clone(),
        };
    }

    let mut scopes = BTreeSet::new();
    let mut changed_crates = BTreeSet::new();
    let mut also_crates = BTreeSet::new();
    // The crates of `ASSEMBLY` that changed themselves, and single tests of them.
    let mut assembly = BTreeSet::new();
    let mut single_tests: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut changed_cli_test = false;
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
            Class::Crate(package) if BASE_CRATES.contains(&package.name.as_str()) => {
                for_everything.push(format!("{path} (base crate)"));
            }
            Class::Crate(package) => {
                scopes.insert(&package.folder);
                changed_crates.insert(package.name.clone());
                if ASSEMBLY.contains(&package.name.as_str()) {
                    let single = single_tests.entry(&package.name).or_default();
                    match assembly_file(path, package) {
                        AssemblyFile::Test(name) => {
                            single.insert(name.to_string());
                            changed_cli_test |= package.name == "hub-cli";
                        }
                        AssemblyFile::Tags => {
                            let rows = changed_tags.get(&package.name).into_iter().flatten();
                            single
                                .extend(rows.filter(|test| package.tests.contains(test)).cloned());
                        }
                        AssemblyFile::Crate => {
                            assembly.insert(package.name.clone());
                        }
                    }
                }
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

    let mut affected = workspace.with_dependents(&changed_crates);
    affected.extend(also_crates);
    affected.retain(|name| !ASSEMBLY.contains(&name.as_str()));
    let mut crates: BTreeMap<String, Pick> = affected
        .iter()
        .map(|name| (name.clone(), Pick::All))
        .collect();
    let has_changed_assembly = !assembly.is_empty();
    affected.extend(assembly);

    let product = affected
        .iter()
        .any(|name| !NOT_PRODUCT.contains(&name.as_str()));
    let e2e = e2e || product;
    // A test file may have `#[ignore]` tests, which no other step runs.
    let real_os = changed_cli_test || REAL_OS_READERS.iter().any(|name| affected.contains(*name));

    for &name in ASSEMBLY {
        if affected.contains(name) {
            crates.insert(name.to_string(), Pick::All);
            continue;
        }
        let mut tests = workspace.tagged(name, |tag| {
            tag.uses
                .as_ref()
                .is_some_and(|uses| !uses.is_disjoint(&affected))
        });
        tests.extend(single_tests.remove(name).unwrap_or_default());
        let for_product = product && name == "hub-core";
        if for_product && workspace.tests_of(name).iter().any(|t| t == BASIC) {
            tests.insert(BASIC.to_string());
        }
        // The CLI's use what it depends on directly.
        let unit_tests = workspace.package(name).is_some_and(|p| {
            (p.has_lib || p.has_bin)
                && (for_product || (name == "hub-cli" && !p.uses.is_disjoint(&affected)))
        });
        if unit_tests {
            crates.insert(name.to_string(), Pick::UnitTestsAnd(Vec::from_iter(tests)));
        } else if !tests.is_empty() {
            crates.insert(name.to_string(), Pick::Binaries(Vec::from_iter(tests)));
        }
    }
    if has_changed_assembly {
        // hub-cli depends on them, not they on it, so cargo does not show that a change to the
        // executable affects the tests that run it.
        for name in workspace.names() {
            let tests = workspace.tagged(name, |tag| tag.runs_the_executable);
            if !ASSEMBLY.contains(&name) && !crates.contains_key(name) && !tests.is_empty() {
                crates.insert(name.to_string(), Pick::Binaries(Vec::from_iter(tests)));
            }
        }
    }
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
            Rust::Crates(crates)
        },
        vitest,
        e2e,
        real_os,
        all: false,
        reasons,
        workspace: workspace.clone(),
    }
}

fn reasons(
    scopes: &BTreeSet<&str>,
    changed_crates: &BTreeSet<String>,
    crates: &BTreeMap<String, Pick>,
    vitest: &Vitest,
    e2e: bool,
    real_os: bool,
) -> String {
    let scopes = Vec::from_iter(scopes.iter().copied()).join(", ");
    let picked = |is_changed: bool| {
        crates
            .iter()
            .filter(|(name, _)| changed_crates.contains(*name) == is_changed)
            .map(|(name, pick)| match pick {
                Pick::All => name.clone(),
                Pick::Binaries(binaries) => format!("{name} ({})", binaries.join(", ")),
                Pick::UnitTestsAnd(binaries) => {
                    let unit_tests = std::iter::once("unit tests");
                    let all = unit_tests.chain(binaries.iter().map(String::as_str));
                    format!("{name} ({})", Vec::from_iter(all).join(", "))
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut testing = Vec::new();
    let mut skipping = Vec::new();
    if crates.is_empty() {
        skipping.push("rust tests");
    }
    let changed = picked(true);
    if !changed.is_empty() {
        testing.push(changed);
    }
    let others = picked(false);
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

/// Which tests to run, before looking at any change.
#[derive(Debug, PartialEq)]
enum Start {
    /// Why everything runs.
    Everything(String),
    Since(Base),
}

#[derive(Debug, PartialEq)]
enum Base {
    /// `HUB_TEST_BASE`
    Rev(String),
    /// The merge-base with `origin/master`.
    Master,
}

/// `test_all` and `test_base` are `HUB_TEST_ALL` and `HUB_TEST_BASE`; empty is the same as not
/// set, because ci.yml can only leave a variable empty.
fn how_to_start(
    all_flag: bool,
    test_all: Option<String>,
    test_base: Option<String>,
    ci: bool,
) -> Start {
    let set = |value: Option<String>| value.filter(|v| !v.is_empty());
    if all_flag {
        Start::Everything("--all".to_string())
    } else if let Some(value) = set(test_all) {
        Start::Everything(format!("HUB_TEST_ALL={value}"))
    } else if let Some(rev) = set(test_base) {
        Start::Since(Base::Rev(rev))
    } else if ci {
        Start::Everything("on CI without HUB_TEST_BASE".to_string())
    } else {
        Start::Since(Base::Master)
    }
}

/// The paths `git diff --name-only -z` prints.
fn diff_paths(output: &str) -> Vec<String> {
    output
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(String::from)
        .collect()
}

/// The paths `git status --porcelain -z` prints: `XY <path>`, and after a rename or a copy the
/// old path as an entry of its own.
fn status_paths(output: &str) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    let mut entries = output.split('\0').filter(|entry| !entry.is_empty());
    while let Some(entry) = entries.next() {
        let (Some(state), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            return Err(format!("git status failed: cannot read {entry:?}"));
        };
        paths.push(path.to_string());
        if state.contains(['R', 'C']) {
            paths.extend(entries.next().map(String::from));
        }
    }
    Ok(paths)
}

/// Sorted, each path once.
fn merge_paths(diff: Vec<String>, status: Vec<String>) -> Vec<String> {
    let paths: BTreeSet<String> = diff.into_iter().chain(status).collect();
    paths.into_iter().collect()
}

/// What `command` prints; the error starts with `name`, the command as the user knows it.
pub(crate) fn output_of(name: &str, command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|e| format!("{name} failed: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let why = match stderr.lines().next() {
            Some(line) => line.to_string(),
            None => output.status.to_string(),
        };
        return Err(format!("{name} failed: {why}"));
    }
    // A path that is not UTF-8 no longer matches its file, which only makes more tests run.
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    output_of(
        &format!("git {}", args[0]),
        Command::new("git").args(args).current_dir(root),
    )
}

/// The tags that are not the ones of `rev`, for the crates of `ASSEMBLY` whose `tags.toml` is in
/// `changed`.
fn read_changed_tags(root: &Path, rev: &str, changed: &[String]) -> Result<ChangedTags, String> {
    let mut found = ChangedTags::new();
    for &name in ASSEMBLY {
        let path = tags::path(name);
        if !changed.contains(&path) {
            continue;
        }
        let listed = git(root, &["ls-tree", "--name-only", rev, "--", &path])?;
        let before = if listed.trim().is_empty() {
            Tags::new()
        } else {
            let text = git(root, &["show", &format!("{rev}:{path}")])?;
            tags::parse(&text).map_err(|e| format!("{path} at {rev}: {e}"))?
        };
        found.insert(
            name.to_string(),
            changed_tags(&before, &tags::read(root, name)?),
        );
    }
    Ok(found)
}

/// The selection for the changes since `base`; the error names the command that failed.
fn since(root: &Path, base: Base, ci: bool) -> Result<Selection, String> {
    let (rev, label) = match base {
        Base::Rev(rev) => (rev.clone(), rev),
        Base::Master => (
            git(root, &["merge-base", "origin/master", "HEAD"])?
                .trim()
                .to_string(),
            "origin/master".to_string(),
        ),
    };
    // Without `--end-of-options` and `--`, a rev that is also a file name or starts with `-`
    // would silently compare less.
    let diff = git(
        root,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            "--end-of-options",
            &rev,
            "--",
        ],
    )?;
    // The diff has the uncommitted changes of tracked files, not the untracked files.
    let status = if ci {
        Vec::new()
    } else {
        status_paths(&git(
            root,
            &["status", "--porcelain", "-z", "--untracked-files=all"],
        )?)?
    };
    let workspace = Workspace::read(root)?;
    let changed = merge_paths(diff_paths(&diff), status);
    Ok(select(
        &changed,
        &workspace,
        &read_changed_tags(root, &rev, &changed)?,
        &label,
        |path| root.join(path).exists(),
    ))
}

/// `--all` taken out of `args`: whether it was there, and the rest. `None` when it is there
/// twice.
pub fn take_all(args: &[String]) -> Option<(bool, Vec<String>)> {
    let (all, rest): (Vec<_>, Vec<_>) = args.iter().cloned().partition(|arg| arg == "--all");
    (all.len() <= 1).then_some((!all.is_empty(), rest))
}

fn or_everything(selection: Result<Selection, String>) -> Selection {
    selection.unwrap_or_else(|e| Selection::everything(&format!("cannot tell what changed: {e}")))
}

/// The tests to run in the repo at `root`; `all_flag` is `--all`.
pub fn read(root: &Path, all_flag: bool) -> Selection {
    let variable = |name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
    let ci = std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| v == "true");
    let start = how_to_start(
        all_flag,
        variable("HUB_TEST_ALL"),
        variable("HUB_TEST_BASE"),
        ci,
    );
    match start {
        Start::Everything(why) => Selection::everything(&why),
        Start::Since(base) => or_everything(since(root, base, ci)),
    }
}

/// The step outputs ci.yml turns the e2e and real-os jobs on with.
fn github_output_lines(selection: &Selection) -> String {
    format!("e2e={}\nreal_os={}\n", selection.e2e, selection.real_os)
}

/// Earlier commands of the step may have written to the file.
fn append_github_output(path: &OsStr, selection: &Selection) -> std::io::Result<()> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?
        .write_all(github_output_lines(selection).as_bytes())
}

/// `cargo xtask changes [--github-output]`
pub fn run(github_output: bool) -> bool {
    let selection = read(&repo_root(), false);
    println!("{}", selection.reasons);
    if !github_output {
        return true;
    }
    let Some(path) = std::env::var_os("GITHUB_OUTPUT").filter(|path| !path.is_empty()) else {
        eprintln!("GITHUB_OUTPUT is not set");
        return false;
    };
    match append_github_output(&path, &selection) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("cannot write {}: {e}", Path::new(&path).display());
            false
        }
    }
}

#[cfg(test)]
mod tests;
