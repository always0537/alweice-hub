//! The paths Hub keeps to itself (I6, decision 19): its data folder, its trash folders, drive
//! roots and the home folder. Two questions: may this item be renamed, moved away, deleted or
//! replaced ([`Protected::item_lock`]), and may something be put in this folder
//! ([`Protected::inside_lock`]).

use std::fs;
use std::path::{Component, Path, PathBuf};

use axum::http::StatusCode;
use serde::Serialize;

use super::Os;
use crate::error::ApiError;
use crate::server::{AppState, Db};

/// Why an item may not be changed. When several fit, `Root` wins over `Hub` over `Trash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Lock {
    /// A drive root or the home folder itself.
    Root,
    /// The data folder, what is in it, or a folder above it.
    Hub,
    /// A trash folder or what is in it.
    Trash,
}

impl Lock {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Lock::Root => "Drives and your home folder can't be changed.",
            Lock::Hub => "Hub needs this folder.",
            Lock::Trash => "Use Recently deleted to manage the trash.",
        }
    }
}

/// `403 PATH_LOCKED` with the words for `lock`.
pub(crate) fn path_locked(lock: Lock) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "PATH_LOCKED", lock.message())
}

/// A path as the parts compared: lower-cased where the file system ignores case.
type Key = Vec<String>;

/// The protected folders, each resolved once so a link or another spelling of a path cannot
/// slip past.
#[derive(Debug, Clone)]
pub(crate) struct Protected {
    os: Os,
    hub: Key,
    home: Option<Key>,
    trash: Vec<Key>,
    roots: Vec<Key>,
}

impl Protected {
    /// Touches the file system (each folder is canonicalized): call it off the async threads.
    pub(crate) fn new(
        os: Os,
        data_dir: &Path,
        home: Option<&Path>,
        trash_roots: &[PathBuf],
    ) -> Protected {
        // A trash folder on a drive that is not there now keeps the path it was saved with.
        let resolved = |p: &Path| key(os, &fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        Protected {
            os,
            hub: resolved(data_dir),
            home: home.map(resolved),
            trash: trash_roots.iter().map(|p| resolved(p)).collect(),
            roots: hub_platform::fs_roots()
                .iter()
                .map(|p| key(os, p))
                .collect(),
        }
    }

    /// Whether the item at `path` may not be renamed, moved away, deleted or replaced. Only its
    /// folder is resolved: a link is judged by where it is, not by what it points to, so a
    /// link to the data folder can be deleted (decision 26).
    pub(crate) fn item_lock(&self, path: &Path) -> Option<Lock> {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Some(Lock::Root);
        };
        if self.roots.contains(&key(self.os, path)) {
            return Some(Lock::Root);
        }
        // A folder that cannot be resolved is gone: the change fails on its own as ITEM_GONE.
        self.lock_of(&key(self.os, &fs::canonicalize(parent).ok()?.join(name)))
    }

    /// [`Protected::item_lock`] of each item named in `dir`, resolving `dir` once.
    pub(crate) fn item_locks_in(&self, dir: &Path, names: &[&str]) -> Vec<Option<Lock>> {
        let Ok(dir) = fs::canonicalize(dir) else {
            return vec![None; names.len()];
        };
        names
            .iter()
            .map(|name| self.lock_of(&key(self.os, &dir.join(name))))
            .collect()
    }

    /// The lock of an item whose folder is already resolved.
    fn lock_of(&self, p: &Key) -> Option<Lock> {
        if self.home.as_ref() == Some(p) {
            Some(Lock::Root)
        } else if starts_with(p, &self.hub) || starts_with(&self.hub, p) {
            Some(Lock::Hub)
        } else if self.trash.iter().any(|t| starts_with(p, t)) {
            Some(Lock::Trash)
        } else {
            None
        }
    }

    /// Why nothing may be put in `dir`, if it is the data folder, a trash folder, or under
    /// one. `dir` is resolved whole, so a link into the data folder is caught; a `dir` that
    /// does not exist yet (an upload makes the folders it needs) is judged by the nearest
    /// folder above it that does.
    pub(crate) fn inside_lock_kind(&self, dir: &Path) -> Option<Lock> {
        let p = key(self.os, &resolve_existing(dir));
        if starts_with(&p, &self.hub) {
            Some(Lock::Hub)
        } else if self.trash.iter().any(|t| starts_with(&p, t)) {
            Some(Lock::Trash)
        } else {
            None
        }
    }

    pub(crate) fn inside_lock(&self, dir: &Path) -> bool {
        self.inside_lock_kind(dir).is_some()
    }
}

/// `dir` canonicalized, or the nearest folder above it that can be, with the rest put back.
fn resolve_existing(dir: &Path) -> PathBuf {
    let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
    let mut at = dir;
    loop {
        if let Ok(found) = fs::canonicalize(at) {
            return rest.iter().rev().fold(found, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                at = parent;
            }
            _ => return dir.to_path_buf(),
        }
    }
}

fn key(os: Os, path: &Path) -> Key {
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .map(|c| {
            let part = c.as_os_str().to_string_lossy();
            match os {
                Os::Windows => part.to_lowercase(),
                Os::Linux => part.into_owned(),
            }
        })
        .collect()
}

/// Whether `path` is `base` or under it, part by part (`.alweice-hub2` is not under
/// `.alweice-hub`).
fn starts_with(path: &Key, base: &Key) -> bool {
    path.len() >= base.len() && path[..base.len()] == base[..]
}

/// Every trash folder this Hub has made.
pub(crate) fn trash_roots(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<PathBuf>> {
    let mut stmt = conn.prepare("SELECT root FROM trash_roots ORDER BY root")?;
    stmt.query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))?
        .collect()
}

/// The protected paths as they are now, for one request that changes files.
pub(crate) async fn protected(state: &AppState) -> Result<Protected, ApiError> {
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("check protected paths", hub_platform::NO_HOME_MESSAGE));
    };
    current(&state.db, state.config.data_dir.clone(), home)
        .await
        .map_err(|e| state.internal("check protected paths", e))
}

/// The protected paths as they are now, from the trash folders in `db`.
pub(crate) async fn current(
    db: &Db,
    data_dir: PathBuf,
    home: PathBuf,
) -> Result<Protected, String> {
    let roots = db
        .call(|c| trash_roots(c))
        .await
        .map_err(|e| format!("read the trash folders: {e}"))?;
    tokio::task::spawn_blocking(move || {
        Protected::new(hub_platform::host_os(), &data_dir, Some(&home), &roots)
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
