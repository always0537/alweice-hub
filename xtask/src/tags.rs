use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::Path;

use toml::Value;

use crate::changes::{ASSEMBLY, Workspace};
use crate::repo_root;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tag {
    pub uses: Option<BTreeSet<String>>,
    pub runs_the_executable: bool,
    pub may_be_empty: bool,
}

pub type Tags = BTreeMap<String, Tag>;

pub fn parse(tags: &str) -> Result<Tags, String> {
    let tags: toml::Table = tags.parse().map_err(|e: toml::de::Error| e.to_string())?;
    tags.into_iter()
        .map(|(binary, tag)| {
            let uses = match tag.get("uses") {
                None => None,
                Some(uses) => Some(
                    texts(uses).ok_or_else(|| format!("{binary}.uses is not a list of texts"))?,
                ),
            };
            let tag = Tag {
                uses,
                runs_the_executable: match tag.get("runs_the_executable") {
                    None => false,
                    Some(Value::String(_)) => true,
                    Some(_) => return Err(format!("{binary}.runs_the_executable is not a reason")),
                },
                may_be_empty: tag.get("may_be_empty").is_some_and(Value::is_str),
            };
            Ok((binary, tag))
        })
        .collect()
}

fn texts(value: &Value) -> Option<BTreeSet<String>> {
    value
        .as_array()?
        .iter()
        .map(|text| text.as_str().map(String::from))
        .collect()
}

pub fn path(name: &str) -> String {
    format!("crates/{name}/tests/tags.toml")
}

pub fn read(root: &Path, name: &str) -> Result<Tags, String> {
    let path = root.join(path(name));
    let tags = match std::fs::read_to_string(&path) {
        Ok(tags) => tags,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Tags::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    parse(&tags).map_err(|e| format!("{}: {e}", path.display()))
}

fn problems(workspace: &Workspace) -> Vec<String> {
    let crates: BTreeSet<&str> = workspace.names().collect();
    let mut problems = Vec::new();
    for &name in &crates {
        let file = path(name);
        let tags: BTreeMap<&str, &Tag> = workspace.tags_of(name).collect();
        let tests = workspace.tests_of(name);
        if ASSEMBLY.contains(&name) {
            for test in tests {
                match tags.get(test.as_str()).map(|tag| &tag.uses) {
                    None => problems.push(format!("{name}::{test}: not in {file}")),
                    Some(uses) if uses.as_ref().is_none_or(BTreeSet::is_empty) => {
                        problems.push(format!("{name}::{test}: no `uses` in {file}"));
                    }
                    Some(_) => {}
                }
            }
        }
        for (&test, tag) in &tags {
            if !tests.iter().any(|t| t == test) {
                problems.push(format!(
                    "{name}::{test}: in {file}, but there is no such test"
                ));
            }
            for used in tag.uses.iter().flatten() {
                if !crates.contains(used.as_str()) {
                    problems.push(format!(
                        "{name}::{test}: uses {used} in {file}, but there is no such crate"
                    ));
                }
            }
        }
    }
    problems
}

pub fn run() -> bool {
    let problems = match Workspace::read(&repo_root()) {
        Ok(workspace) => problems(&workspace),
        Err(e) => vec![e],
    };
    if problems.is_empty() {
        println!("check-tags: ok");
        return true;
    }
    for problem in &problems {
        eprintln!("{problem}");
    }
    eprintln!("check-tags: {} problems", problems.len());
    false
}

#[cfg(test)]
mod tests;
