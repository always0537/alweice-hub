//! `cargo xtask check-layers`: the crates in `TABLE` depend on each other only along the edges in
//! it. A new edge between them is a design decision, made in ADR-66-4 before it is added here.
//!
//! Crates outside the table (the lower ones such as `hub-platform`, `hub-cli`, `xtask`, third
//! parties) are not checked, on either side of an edge. A crate of the table that does not exist
//! yet is skipped.

use serde_json::Value;

use crate::changes::{array, output_of, string};
use crate::ci::cargo_command;
use crate::repo_root;

#[derive(Debug, Clone, Copy)]
enum Edges {
    /// To every crate of the table.
    All,
    Only(&'static [&'static str]),
}

impl Edges {
    fn allow(self, to: &str) -> bool {
        match self {
            Edges::All => true,
            Edges::Only(names) => names.contains(&to),
        }
    }
}

struct Row {
    name: &'static str,
    /// Normal and build dependencies; dev-dependencies may use them too.
    normal: Edges,
    /// What only dev-dependencies may use besides.
    dev: Edges,
}

const fn row(
    name: &'static str,
    normal: &'static [&'static str],
    dev: &'static [&'static str],
) -> Row {
    Row {
        name,
        normal: Edges::Only(normal),
        dev: Edges::Only(dev),
    }
}

const TABLE: &[Row] = &[
    row("hub-agent-base", &[], &[]),
    row("hub-agent-claude", &["hub-agent-base"], &[]),
    row("hub-agent-codex", &["hub-agent-base"], &[]),
    row("hub-agent-agy", &["hub-agent-base"], &[]),
    row(
        "hub-agent",
        &[
            "hub-agent-base",
            "hub-agent-claude",
            "hub-agent-codex",
            "hub-agent-agy",
        ],
        &[],
    ),
    row("hub-base", &[], &[]),
    row("hub-files", &["hub-base"], &[]),
    row("hub-folders", &["hub-base"], &[]),
    row(
        "hub-agents",
        &["hub-base", "hub-agent-base"],
        &["hub-agent"],
    ),
    row(
        "hub-plugins",
        &["hub-base", "hub-agent-base", "hub-files", "hub-folders"],
        &["hub-agents", "hub-agent"],
    ),
    row(
        "hub-sessions",
        &["hub-base", "hub-agent-base", "hub-files", "hub-folders"],
        &["hub-agents", "hub-agent"],
    ),
    row("hub-services", &["hub-base"], &[]),
    row("hub-machines", &["hub-base"], &[]),
    row("hub-terminals", &["hub-base", "hub-folders"], &[]),
    row(
        "hub-transfers",
        &["hub-base", "hub-machines", "hub-files"],
        &[],
    ),
    Row {
        name: "hub-core",
        normal: Edges::All,
        dev: Edges::All,
    },
];

fn row_of(name: &str) -> Option<&'static Row> {
    TABLE.iter().find(|row| row.name == name)
}

/// One line for each edge the table does not allow, in what
/// `cargo metadata --format-version 1 --no-deps` printed; the error names the field that cannot be
/// read.
fn check(metadata: &str) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_str(metadata).map_err(|e| format!("not JSON: {e}"))?;
    let members = array(&value, "workspace_members", "")?;
    let mut problems = Vec::new();
    for (i, package) in array(&value, "packages", "")?.iter().enumerate() {
        if !members.contains(&package["id"]) {
            continue;
        }
        let at = format!("packages[{i}].");
        let Some(from) = row_of(string(package, "name", &at)?) else {
            continue;
        };
        for (j, dependency) in array(package, "dependencies", &at)?.iter().enumerate() {
            // Without a path it is from a registry, whatever its name.
            if !dependency["path"].is_string() {
                continue;
            }
            let at = format!("{at}dependencies[{j}].");
            let Some(to) = row_of(string(dependency, "name", &at)?) else {
                continue;
            };
            let kind = match &dependency["kind"] {
                Value::Null => "normal",
                _ => string(dependency, "kind", &at)?,
            };
            let allowed = from.normal.allow(to.name) || (kind == "dev" && from.dev.allow(to.name));
            let problem = format!("{} → {} ({kind}) is not allowed", from.name, to.name);
            // A crate may name the same one again for another target.
            if !allowed && !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    Ok(problems)
}

pub fn run() -> bool {
    let problems = output_of(
        "cargo metadata",
        cargo_command()
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .current_dir(repo_root()),
    )
    .and_then(|metadata| check(&metadata).map_err(|e| format!("cargo metadata failed: {e}")));
    match problems {
        Ok(problems) if problems.is_empty() => {
            println!("check-layers: ok");
            true
        }
        Ok(problems) => {
            for problem in &problems {
                eprintln!("{problem}");
            }
            eprintln!(
                "check-layers: {} edges outside the table in DESIGN (ADR-66-4)",
                problems.len()
            );
            false
        }
        Err(e) => {
            eprintln!("check-layers: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests;
