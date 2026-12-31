use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::path::Path;

use toml::{Table, Value};

use super::{Workspace, git};

type WhyEverything = String;

type ChangedCrates = Result<BTreeSet<String>, WhyEverything>;

pub type ChangedSettings = BTreeMap<String, ChangedCrates>;

type Compare = fn(&str, &str, &Workspace) -> ChangedCrates;

const COMPARED: &[(&str, Compare)] = &[
    ("Cargo.lock", crates_of_changed_lock),
    ("Cargo.toml", crates_of_changed_manifest),
];

pub fn read(root: &Path, rev: &str, changed: &[String], workspace: &Workspace) -> ChangedSettings {
    COMPARED
        .iter()
        .filter(|(path, _)| changed.iter().any(|c| c == path))
        .map(|(path, compare)| {
            let crates = before_and_now(root, rev, path)
                .map_err(cannot_read)
                .and_then(|(before, now)| compare(&before, &now, workspace));
            (path.to_string(), crates)
        })
        .collect()
}

fn before_and_now(root: &Path, rev: &str, path: &str) -> Result<(String, String), String> {
    let before = git(root, &["show", &format!("{rev}:{path}")])?;
    let now = std::fs::read_to_string(root.join(path)).map_err(|e| e.to_string())?;
    Ok((before, now))
}

fn cannot_read(why: impl Display) -> WhyEverything {
    format!("cannot read: {why}")
}

fn parse(text: &str) -> Result<Table, String> {
    text.parse()
        .map_err(|e: toml::de::Error| e.message().to_string())
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct PackageId {
    name: String,
    version: String,
    source: Option<String>,
}

impl PackageId {
    fn parse(package: &Value) -> Result<PackageId, String> {
        let needed = |field| text_of(package, field).ok_or(format!("a package has no {field}"));
        Ok(PackageId {
            name: needed("name")?,
            version: needed("version")?,
            source: text_of(package, "source"),
        })
    }

    /// Cargo writes `name`, `name version` or `name version (source)`, the source without the
    /// `#commit` of a git package.
    fn is_named_by(&self, dependency: &str) -> bool {
        let mut parts = dependency.splitn(3, ' ');
        let is_source = |text: &str| {
            let text = text.trim_start_matches('(').trim_end_matches(')');
            self.source
                .as_deref()
                .and_then(|source| source.strip_prefix(text))
                .is_some_and(|commit| commit.is_empty() || commit.starts_with('#'))
        };
        parts.next() == Some(&self.name)
            && parts.next().is_none_or(|version| version == self.version)
            && parts.next().is_none_or(is_source)
    }
}

fn text_of(package: &Value, field: &str) -> Option<String> {
    package.get(field)?.as_str().map(String::from)
}

#[derive(Debug, PartialEq)]
struct Locked {
    checksum: Option<String>,
    uses: BTreeSet<PackageId>,
}

#[derive(Debug)]
struct Lock(BTreeMap<PackageId, Locked>);

impl Lock {
    fn parse(text: &str) -> Result<Lock, String> {
        let table = parse(text)?;
        let packages = table
            .get("package")
            .and_then(Value::as_array)
            .ok_or("no list of packages")?;
        let ids = packages
            .iter()
            .map(PackageId::parse)
            .collect::<Result<Vec<_>, _>>()?;
        let mut by_name: BTreeMap<&str, Vec<&PackageId>> = BTreeMap::new();
        for id in &ids {
            by_name.entry(&id.name).or_default().push(id);
        }
        let find = |dependency: &Value| {
            let dependency = dependency.as_str().ok_or("a dependency is not text")?;
            let name = dependency.split(' ').next().unwrap_or_default();
            let same_name = by_name.get(name).into_iter().flatten();
            let mut named = same_name.filter(|id| id.is_named_by(dependency));
            match (named.next(), named.next()) {
                (Some(&id), None) => Ok(id.clone()),
                _ => Err(format!("{dependency:?} does not name one package")),
            }
        };
        let mut locked = BTreeMap::new();
        for (package, id) in packages.iter().zip(&ids) {
            let dependencies = package.get("dependencies").and_then(Value::as_array);
            let uses = dependencies
                .into_iter()
                .flatten()
                .map(find)
                .collect::<Result<_, String>>()?;
            let checksum = text_of(package, "checksum");
            locked.insert(id.clone(), Locked { checksum, uses });
        }
        Ok(Lock(locked))
    }

    fn new_or_changed_since(&self, before: &Lock) -> Vec<&PackageId> {
        self.0
            .iter()
            .filter(|(id, locked)| before.0.get(*id) != Some(*locked))
            .map(|(id, _)| id)
            .collect()
    }

    fn gone_in(&self, now: &Lock) -> Vec<&PackageId> {
        self.0
            .keys()
            .filter(|id| !now.0.contains_key(*id))
            .collect()
    }

    fn nearest_crates_using(
        &self,
        packages: Vec<&PackageId>,
        crates: &BTreeSet<&str>,
    ) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut seen: BTreeSet<&PackageId> = packages.iter().copied().collect();
        let mut waiting = packages;
        while let Some(id) = waiting.pop() {
            if id.source.is_none() && crates.contains(id.name.as_str()) {
                found.insert(id.name.clone());
                continue;
            }
            for (user, locked) in &self.0 {
                if locked.uses.contains(id) && seen.insert(user) {
                    waiting.push(user);
                }
            }
        }
        found
    }
}

fn crates_of_changed_lock(before: &str, now: &str, workspace: &Workspace) -> ChangedCrates {
    let before = Lock::parse(before).map_err(cannot_read)?;
    let now = Lock::parse(now).map_err(cannot_read)?;
    let crates = workspace.names().collect();
    let mut found = now.nearest_crates_using(now.new_or_changed_since(&before), &crates);
    found.extend(before.nearest_crates_using(before.gone_in(&now), &crates));
    Ok(found)
}

fn sections(manifest: Table) -> BTreeMap<String, Value> {
    let mut found = BTreeMap::new();
    for (name, section) in manifest {
        match section {
            Value::Table(parts) if name == "workspace" => {
                for (part, value) in parts {
                    found.insert(format!("workspace.{part}"), value);
                }
            }
            section => {
                found.insert(name, section);
            }
        }
    }
    found
}

fn changed_keys(before: Option<&Value>, now: Option<&Value>) -> BTreeSet<String> {
    let empty = Table::new();
    let table = |section: Option<&Value>| section.and_then(Value::as_table).cloned();
    let before = table(before).unwrap_or_else(|| empty.clone());
    let now = table(now).unwrap_or(empty);
    before
        .keys()
        .chain(now.keys())
        .filter(|key| before.get(*key) != now.get(*key))
        .cloned()
        .collect()
}

fn keeps_every_member(before: Option<&Value>, now: Option<&Value>) -> bool {
    let list = |section: Option<&Value>| section.and_then(Value::as_array).cloned();
    let before = list(before).unwrap_or_default();
    let now = list(now).unwrap_or_default();
    before.iter().all(|member| now.contains(member))
}

fn crates_of_changed_manifest(before: &str, now: &str, workspace: &Workspace) -> ChangedCrates {
    let before = sections(parse(before).map_err(cannot_read)?);
    let now = sections(parse(now).map_err(cannot_read)?);
    let mut found = BTreeSet::new();
    for name in before.keys().chain(now.keys()) {
        let (before, now) = (before.get(name), now.get(name));
        if before == now {
            continue;
        }
        match name.as_str() {
            "workspace.dependencies" => {
                found.extend(workspace.that_declare(&changed_keys(before, now)));
            }
            "workspace.members" if keeps_every_member(before, now) => {}
            _ => return Err(name.clone()),
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
