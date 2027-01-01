use std::path::Path;

use super::{diff_paths, git};
use crate::version::{parse, workspace_version};

const MANIFEST: &str = "Cargo.toml";

const FILES: [&str; 4] = [
    MANIFEST,
    "Cargo.lock",
    "web/package.json",
    "web/package-lock.json",
];

struct Changed {
    path: String,
    before: String,
    now: String,
}

fn has_only_new_versions(changed: &[Changed]) -> bool {
    let Some(manifest) = changed.iter().find(|file| file.path == MANIFEST) else {
        return false;
    };
    let versions = (
        workspace_version(&manifest.before),
        workspace_version(&manifest.now),
    );
    let (Some(old), Some(new)) = versions else {
        return false;
    };
    if old == new || parse(&old).is_none() || parse(&new).is_none() {
        return false;
    }
    let (old, new) = (format!("\"{old}\""), format!("\"{new}\""));
    changed.iter().all(|file| {
        let (before, now) = (file.before.lines(), file.now.lines());
        before.clone().count() == now.clone().count()
            && before
                .zip(now)
                .all(|(before, now)| before == now || before.replace(&old, &new) == now)
    })
}

pub(super) fn is_all(root: &Path, rev: &str, changed: &[String]) -> Result<bool, String> {
    if changed.is_empty() || !changed.iter().all(|path| FILES.contains(&path.as_str())) {
        return Ok(false);
    }
    let read = |path: &String| {
        Ok(Changed {
            path: path.clone(),
            before: git(root, &["show", &format!("{rev}:{path}")])?,
            now: std::fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))?,
        })
    };
    let changed = changed
        .iter()
        .map(read)
        .collect::<Result<Vec<_>, String>>()?;
    Ok(has_only_new_versions(&changed))
}

pub fn is_all_since(root: &Path, rev: &str) -> Result<bool, String> {
    let names = ["diff", "--name-only", "--no-renames", "-z"];
    let diff = git(
        root,
        &[&names[..], &["--end-of-options", rev, "--"]].concat(),
    )?;
    is_all(root, rev, &diff_paths(&diff))
}

#[cfg(test)]
mod tests;
