//! The users' own plugins that are kept while the Hub's takes their place, for agents that cannot
//! have both: `<agent id>/<plugin>`, whole as soon as it has that name. One can be the only copy
//! there is, so nothing is deleted here that nobody asked for but what is not finished.
//!
//! Everything here blocks.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use hub_agent_base::quota::mask;
use hub_base::ids::new_hex_id;
use hub_files::manage::place::{EntryKind, children, walk_no_follow};
use hub_files::trash::remove_item;

use super::package::TMP;
use super::service::{move_folder, remove_folder};

pub(super) struct Backups {
    pub root: PathBuf,
}

impl Backups {
    /// Where the plugin `name` of the agent with the id `agent` is kept.
    pub fn of(&self, agent: &str, name: &str) -> PathBuf {
        self.root.join(agent).join(name)
    }

    /// Deletes what a Hub that stopped half way left. Call it before anything uses the folder.
    pub fn sweep(&self) {
        for agent in children(&self.root).unwrap_or_default() {
            let folder = self.root.join(agent);
            for left in children(&folder).unwrap_or_default() {
                if left.to_string_lossy().starts_with(TMP) {
                    let _ = remove_item(&folder.join(left));
                }
            }
        }
    }
}

/// A new name beside `backup` for what is not kept.
pub(super) fn beside(backup: &Path) -> PathBuf {
    backup.with_file_name(format!("{TMP}{}", new_hex_id()))
}

/// Whether there is one; also when nobody can tell.
pub(super) fn is_there(backup: &Path) -> bool {
    !matches!(fs::symlink_metadata(backup), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// Deletes the backup; one that is not there is fine. It is gone once it has another name, and
/// what cannot be deleted then goes when the core starts. After an error it is as it was.
pub(super) fn delete(backup: &Path) -> io::Result<()> {
    if !is_there(backup) {
        return Ok(());
    }
    let gone = beside(backup);
    move_folder(backup, &gone)?;
    let _ = remove_folder(&gone);
    Ok(())
}

/// Before a move is written down in an agent whose list has the user's own copy: deletes the
/// backup an earlier one could not, which would be put back in place of a newer one. An error
/// says why it cannot be.
pub(super) fn forget(backup: &Path) -> Result<(), String> {
    delete(backup).map_err(|e| mask(&format!("An earlier backup can't be deleted: {e}")))
}

/// Whether both folders have the same files, by name and size.
pub(super) fn are_alike(a: &Path, b: &Path) -> bool {
    match (files_in(a), files_in(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn files_in(folder: &Path) -> io::Result<BTreeMap<String, u64>> {
    let mut files = BTreeMap::new();
    for item in walk_no_follow(folder) {
        let item = item?;
        if item.kind != EntryKind::Dir {
            files.insert(item.rel, item.len);
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests;
