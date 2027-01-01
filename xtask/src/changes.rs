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

pub mod new_version;
mod settings;

use settings::ChangedSettings;

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub rust: Rust,
    pub vitest: Vitest,
    pub e2e: bool,
    pub real_os: bool,
    pub all: bool,
    pub reasons: String,
    pub workspace: Workspace,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rust {
    All,
    None,
    Crates(BTreeMap<String, Pick>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    All,
    Binaries(Vec<String>),
    UnitTestsAnd(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Vitest {
    All,
    None,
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

    fn nothing(why: String, workspace: &Workspace) -> Selection {
        Selection {
            rust: Rust::None,
            vitest: Vitest::None,
            e2e: false,
            real_os: false,
            all: false,
            reasons: why,
            workspace: workspace.clone(),
        }
    }

    fn os_related_only(&self) -> Selection {
        if self.all {
            return Selection {
                reasons: format!(
                    "{}; Windows PR: everything, not OS-related only",
                    self.reasons
                ),
                ..self.clone()
            };
        }
        let picked = match &self.rust {
            Rust::Crates(crates) => crates.clone(),
            Rust::All | Rust::None => BTreeMap::new(),
        };
        let kept: BTreeMap<String, Pick> = picked
            .iter()
            .filter_map(|(name, pick)| Some((name.clone(), self.workspace.os_related(name, pick)?)))
            .collect();
        let mut skipping = Vec::new();
        if kept.len() < picked.len() {
            skipping.push(format!("{} crates", picked.len() - kept.len()));
        }
        if self.vitest != Vitest::None {
            skipping.push("vitest".to_string());
        }
        let mut reasons = format!("{}; Windows PR: OS-related only", self.reasons);
        if !skipping.is_empty() {
            reasons += &format!(", skipping {}", skipping.join(" and "));
        }
        let rust = if kept.is_empty() {
            reasons += "; no rust tests";
            Rust::None
        } else {
            reasons += &format!("; testing {}", pick_texts(&kept).join(", "));
            Rust::Crates(kept)
        };
        Selection {
            rust,
            vitest: Vitest::None,
            reasons,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Package {
    name: String,
    folder: String,
    uses: BTreeSet<String>,
    declares: BTreeSet<String>,
    tests: Vec<String>,
    has_lib: bool,
    has_bin: bool,
    features: BTreeSet<String>,
    tags: Tags,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    packages: Vec<Package>,
}

impl Workspace {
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
                let dependencies = array(package, "dependencies", at)?;
                let declares = dependencies
                    .iter()
                    .filter_map(|d| d["rename"].as_str().or(d["name"].as_str()))
                    .map(String::from)
                    .collect();
                let uses = dependencies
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
                    declares,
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

    pub fn with_tags(
        mut self,
        tags: impl Fn(&str) -> Result<Tags, String>,
    ) -> Result<Workspace, String> {
        for package in &mut self.packages {
            package.tags = tags(&package.name)?;
        }
        Ok(self)
    }

    pub fn tags_of(&self, name: &str) -> impl Iterator<Item = (&str, &Tag)> {
        self.package(name)
            .into_iter()
            .flat_map(|p| p.tags.iter().map(|(test, tag)| (test.as_str(), tag)))
    }

    fn tagged(&self, name: &str, fits: impl Fn(&Tag) -> bool) -> BTreeSet<String> {
        let tests = self.tests_of(name);
        self.tags_of(name)
            .filter(|(test, tag)| fits(tag) && tests.iter().any(|t| t == test))
            .map(|(test, _)| test.to_string())
            .collect()
    }

    pub fn runs_the_executable(&self, name: &str, test: &str) -> bool {
        self.tags_of(name)
            .any(|(tagged, tag)| tagged == test && tag.runs_the_executable)
    }

    fn os_related(&self, name: &str, pick: &Pick) -> Option<Pick> {
        if name == OS_CRATE {
            return Some(pick.clone());
        }
        let mut tests = self.tagged(name, |tag| tag.runs_the_executable);
        if let Pick::Binaries(picked) | Pick::UnitTestsAnd(picked) = pick {
            tests.retain(|test| picked.contains(test));
        }
        (!tests.is_empty()).then(|| Pick::Binaries(Vec::from_iter(tests)))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.packages.iter().map(|p| p.name.as_str())
    }

    fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.name == name)
    }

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

    fn package_in_crates(&self, path: &str) -> Option<&Package> {
        let (folder, _) = path.strip_prefix("crates/")?.split_once('/')?;
        self.packages
            .iter()
            .find(|p| p.folder.strip_prefix("crates/") == Some(folder))
    }

    fn that_declare(&self, dependencies: &BTreeSet<String>) -> BTreeSet<String> {
        self.packages
            .iter()
            .filter(|p| !p.declares.is_disjoint(dependencies))
            .map(|p| p.name.clone())
            .collect()
    }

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

/// On Windows cargo writes `\`.
fn package_folder(manifest: &str, root: &str) -> Option<String> {
    let manifest = manifest.replace('\\', "/");
    let root = root.replace('\\', "/");
    manifest
        .strip_prefix(root.trim_end_matches('/'))?
        .strip_prefix('/')?
        .strip_suffix("/Cargo.toml")
        .map(String::from)
}

struct XtaskFiles {
    e2e: bool,
    paths: &'static [&'static str],
}

const XTASK_FILES: &[XtaskFiles] = &[
    XtaskFiles {
        e2e: true,
        paths: &[
            "xtask/src/dist.rs",
            "xtask/src/e2e.rs",
            "xtask/src/e2e/",
            "xtask/src/e2e_imports.rs",
            "xtask/src/e2e_report.rs",
            "xtask/src/e2e_report/",
        ],
    },
    XtaskFiles {
        e2e: false,
        paths: &[
            "xtask/release-features.txt",
            "xtask/src/hakari/",
            "xtask/src/kinds.rs",
            "xtask/src/layers.rs",
            "xtask/src/layers/",
            "xtask/src/platform.rs",
            "xtask/src/release/",
            "xtask/src/smoke.rs",
            "xtask/src/web_tarball.rs",
            "xtask/src/workflows.rs",
        ],
    },
];

fn xtask_files(path: &str) -> Option<&'static XtaskFiles> {
    let is_listed =
        |listed: &&str| path == *listed || (listed.ends_with('/') && path.starts_with(*listed));
    XTASK_FILES
        .iter()
        .find(|files| files.paths.iter().any(is_listed))
}

enum Class<'a> {
    E2e,
    /// `vitest related` does not follow a file that tests read with `fs`.
    WebAll,
    Web(&'a str),
    Crate(&'a Package),
    Xtask {
        e2e: bool,
    },
    Shared,
    Docs,
    Unclassified,
}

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
    } else if let Some(files) = xtask_files(path) {
        Class::Xtask { e2e: files.e2e }
    } else if SHARED_FILES.contains(&path) || SHARED_FOLDERS.iter().any(|f| path.starts_with(f)) {
        Class::Shared
    } else if path.starts_with("docs/") || path.starts_with("prd/") || path.ends_with(".md") {
        Class::Docs
    } else {
        Class::Unclassified
    }
}

fn is_web_setting(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    (name.ends_with(".json") && (name.starts_with("package") || name.starts_with("tsconfig")))
        || (name.starts_with("vite") && name.contains(".config."))
}

enum Reader {
    Crate(&'static str),
    Vitest(&'static str),
}

const READ_ELSEWHERE: &[(&str, Reader)] = &[
    ("README.md", Reader::Crate("xtask")),
    (
        "crates/hub-sessions/src/pictures/frame.js",
        Reader::Vitest("tests/picture-frame.test.ts"),
    ),
    ("web/package.json", Reader::Crate("xtask")),
];

pub(crate) const ASSEMBLY: &[&str] = &["hub-core", "hub-cli"];

const BASE_CRATES: &[&str] = &["hub-base", "hub-mask", "workspace-hack"];

const NOT_PRODUCT: &[&str] = &["xtask", "workspace-hack"];

const OS_CRATE: &str = "hub-platform";

const REAL_OS_READERS: &[&str] = &["hub-cli", "hub-client", "hub-core", "hub-platform"];

const BASIC: &str = "basic";

enum AssemblyFile<'a> {
    Test(&'a str),
    Tags,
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

type ChangedTags = BTreeMap<String, BTreeSet<String>>;

fn changed_tags(before: &Tags, now: &Tags) -> BTreeSet<String> {
    before
        .keys()
        .chain(now.keys())
        .filter(|test| before.get(*test) != now.get(*test))
        .cloned()
        .collect()
}

pub fn select(
    changed: &[String],
    workspace: &Workspace,
    changed_tags: &ChangedTags,
    changed_settings: &ChangedSettings,
    base_label: &str,
    exists: impl Fn(&str) -> bool,
) -> Selection {
    let changed: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    if changed.is_empty() {
        return Selection::nothing(format!("no changes since {base_label}"), workspace);
    }

    let mut scopes = BTreeSet::new();
    let mut changed_crates = BTreeSet::new();
    let mut also_crates = BTreeSet::new();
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
            Class::Xtask { e2e: with_e2e } => {
                scopes.insert("xtask");
                changed_crates.insert("xtask".to_string());
                e2e |= with_e2e;
            }
            Class::Docs => {
                scopes.insert("docs");
            }
            Class::Shared => match changed_settings.get(path) {
                None => for_everything.push(format!("{path} (shared settings)")),
                Some(Err(why)) => for_everything.push(format!("{path} ({why})")),
                Some(Ok(crates)) => {
                    scopes.insert(path);
                    for name in crates {
                        if BASE_CRATES.contains(&name.as_str()) {
                            for_everything.push(format!("{path} (base crate {name})"));
                        }
                        if ASSEMBLY.contains(&name.as_str()) {
                            assembly.insert(name.clone());
                        }
                        changed_crates.insert(name.clone());
                    }
                }
            },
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

fn pick_texts<'a>(picks: impl IntoIterator<Item = (&'a String, &'a Pick)>) -> Vec<String> {
    picks
        .into_iter()
        .map(|(name, pick)| match pick {
            Pick::All => name.clone(),
            Pick::Binaries(binaries) => format!("{name} ({})", binaries.join(", ")),
            Pick::UnitTestsAnd(binaries) => {
                let unit_tests = std::iter::once("unit tests");
                let all = unit_tests.chain(binaries.iter().map(String::as_str));
                format!("{name} ({})", Vec::from_iter(all).join(", "))
            }
        })
        .collect()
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
        let picks = crates
            .iter()
            .filter(|(name, _)| changed_crates.contains(*name) == is_changed);
        pick_texts(picks).join(", ")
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

#[derive(Debug, PartialEq)]
enum Start {
    Everything(String),
    Since(Base),
}

#[derive(Debug, PartialEq)]
enum Base {
    Rev(String),
    Master,
}

/// Empty is the same as not set, because ci.yml can only leave a variable empty.
fn set(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

fn how_to_start(
    all_flag: bool,
    test_all: Option<String>,
    test_base: Option<String>,
    ci: bool,
) -> Start {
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

fn merge_paths(diff: Vec<String>, status: Vec<String>) -> Vec<String> {
    let paths: BTreeSet<String> = diff.into_iter().chain(status).collect();
    paths.into_iter().collect()
}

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
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    output_of(
        &format!("git {}", args[0]),
        Command::new("git").args(args).current_dir(root),
    )
}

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
    if new_version::is_all(root, &rev, &changed)? {
        let why = "changed: only the version → no tests".to_string();
        return Ok(Selection::nothing(why, &workspace));
    }
    Ok(select(
        &changed,
        &workspace,
        &read_changed_tags(root, &rev, &changed)?,
        &settings::read(root, &rev, &changed, &workspace),
        &label,
        |path| root.join(path).exists(),
    ))
}

pub fn take_all(args: &[String]) -> Option<(bool, Vec<String>)> {
    let (all, rest): (Vec<_>, Vec<_>) = args.iter().cloned().partition(|arg| arg == "--all");
    (all.len() <= 1).then_some((!all.is_empty(), rest))
}

fn or_everything(selection: Result<Selection, String>) -> Selection {
    selection.unwrap_or_else(|e| Selection::everything(&format!("cannot tell what changed: {e}")))
}

fn variable(name: &str) -> Option<String> {
    std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())
}

pub fn read(root: &Path, all_flag: bool) -> Selection {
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

fn limited(selection: &Selection, os_only: Option<String>) -> Selection {
    match set(os_only) {
        Some(_) => selection.os_related_only(),
        None => selection.clone(),
    }
}

pub fn for_tests(selection: &Selection) -> Selection {
    limited(selection, variable("HUB_TEST_OS_ONLY"))
}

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

pub fn run(github_output: bool) -> bool {
    let selection = read(&repo_root(), false);
    println!("{}", for_tests(&selection).reasons);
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
