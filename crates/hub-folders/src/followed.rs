use std::path::{Path, PathBuf};

use hub_platform::{dir_key, normalize_dir};

use crate::Folders;
use crate::probe::{self, Probe, RepoProbe};
use crate::reader::Unreadable;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) root: PathBuf,
    pub(crate) repo: String,
}

impl Place {
    pub(crate) fn of(probe: &RepoProbe) -> Place {
        Place {
            root: probe.toplevel.clone(),
            repo: probe.repo.key.clone(),
        }
    }
}

fn key_of(path: &str) -> Option<String> {
    let path = normalize_dir(path, Path::new("/")).ok()?;
    Some(dir_key(&path))
}

impl Folders {
    pub(crate) fn git(&self) -> Option<&Path> {
        self.git.as_deref()
    }

    pub(crate) fn followed(&self, folder: &str) -> Option<PathBuf> {
        let state = self.lock();
        let entry = state.entries.get(&key_of(folder)?)?;
        Some(entry.cwd.clone())
    }

    pub(crate) async fn followed_root(&self, root: &str) -> Option<PathBuf> {
        let key = key_of(root)?;
        let mut looked = self.looked.subscribe();
        loop {
            {
                let state = self.lock();
                let mut places = state.entries.values().filter_map(|e| e.place.as_ref());
                if let Some(place) = places.find(|place| dir_key(&place.root) == key) {
                    return Some(place.root.clone());
                }
                if state.entries.values().all(|entry| entry.checked) {
                    return None;
                }
            }
            looked.changed().await.ok()?;
        }
    }

    pub(crate) async fn place_of(&self, cwd: &Path) -> Result<Place, Unreadable> {
        let key = dir_key(cwd);
        let mut looked = self.looked.subscribe();
        loop {
            {
                let state = self.lock();
                let Some(entry) = state.entries.get(&key) else {
                    break;
                };
                if let Some(place) = &entry.place {
                    return Ok(place.clone());
                }
                if entry.checked {
                    break;
                }
            }
            if looked.changed().await.is_err() {
                break;
            }
        }
        match probe::probe(self.git(), cwd).await {
            Probe::Repo(found) => {
                let place = Place::of(&found);
                if let Some(entry) = self.lock().entries.get_mut(&key) {
                    entry.place = Some(place.clone());
                }
                Ok(place)
            }
            Probe::Plain { .. } => Err(not_a_repo()),
            Probe::Unreadable(why) => Err(Unreadable(why)),
        }
    }
}

fn not_a_repo() -> Unreadable {
    Unreadable("This folder is not in a git repository.".to_string())
}

#[cfg(test)]
mod tests;
