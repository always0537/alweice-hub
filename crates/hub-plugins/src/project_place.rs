use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::plugins::ProjectProblem;
use hub_agent_base::registry::Record;
use hub_agent_base::{AgentEnv, Kinds, dir_path};
use hub_folders::Listed;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    key: String,
    root: PathBuf,
    is_repo: bool,
}

impl Place {
    pub fn listed(projects: &[Listed], key: &str) -> Option<Place> {
        let project = projects.iter().find(|project| project.key == key)?;
        Some(Place {
            key: project.key.clone(),
            root: project.root.clone(),
            is_repo: project.is_repo,
        })
    }

    pub fn written(key: &str, root: &Path) -> Place {
        Place {
            key: key.to_string(),
            root: root.to_path_buf(),
            is_repo: has_git(root),
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn is_repo(&self) -> bool {
        self.is_repo
    }

    pub fn check(&self) -> Result<(), ProjectProblem> {
        match self.root.is_dir() && (!self.is_repo || has_git(&self.root)) {
            true => Ok(()),
            false => Err(ProjectProblem::Missing),
        }
    }

    /// Someone can work in their home folder, where these are the settings of an account.
    pub fn check_paths(
        &self,
        paths: &BTreeSet<String>,
        accounts: &AccountFolders,
    ) -> Result<(), ProjectProblem> {
        let folders = paths.iter().filter_map(|path| path.split('/').next());
        let folders: BTreeSet<PathBuf> = folders.map(|folder| self.root.join(folder)).collect();
        match folders.iter().any(|folder| accounts.has(folder)) {
            true => Err(ProjectProblem::AccountFolder),
            false => Ok(()),
        }
    }
}

/// Outside Git a link to a folder and the folder are two projects.
pub(super) fn shared(projects: &[Listed]) -> BTreeMap<String, Vec<String>> {
    let mut by_folder: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for project in projects {
        if let Ok(real) = fs::canonicalize(&project.root) {
            by_folder.entry(real).or_default().push(project.key.clone());
        }
    }
    let shared = by_folder.into_values().filter(|keys| keys.len() > 1);
    let shared =
        shared.flat_map(|keys| keys.clone().into_iter().map(move |key| (key, keys.clone())));
    shared.collect()
}

fn has_git(root: &Path) -> bool {
    fs::symlink_metadata(root.join(".git")).is_ok()
}

pub(super) struct AccountFolders(Vec<PathBuf>);

impl AccountFolders {
    pub fn of(env: &AgentEnv, records: &[Record], kinds: &Kinds) -> AccountFolders {
        let defaults = kinds.iter().map(|kind| (kind, None));
        let registered = records.iter().filter_map(|record| {
            let dir = record.dir.as_deref().map(Path::new);
            Some((kinds.find(&record.kind)?, dir))
        });
        let all = defaults.chain(registered);
        let all = all.map(|(kind, dir)| dir_path(kind, &env.home, dir));
        AccountFolders(all.flat_map(|dir| spellings(&dir)).collect())
    }

    fn has(&self, folder: &Path) -> bool {
        let is_in = |folder: &PathBuf| self.0.iter().any(|account| folder.starts_with(account));
        spellings(folder).iter().any(is_in)
    }
}

fn spellings(folder: &Path) -> Vec<PathBuf> {
    let real = folder.ancestors().find_map(|there| {
        let real = fs::canonicalize(there).ok()?;
        Some(real.join(folder.strip_prefix(there).ok()?))
    });
    let all = [Some(folder.to_path_buf()), real].into_iter().flatten();
    all.map(|path| PathBuf::from(hub_platform::dir_key(&path)))
        .collect()
}

#[cfg(test)]
mod tests;
