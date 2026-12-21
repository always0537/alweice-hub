//! A moved folder's originals into one trash item, file by file (PRD-39 ADR-39-4): the first
//! file makes the item, named and placed as the whole folder, and each one after goes into it
//! at its own place under the folder.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;

use super::{FILES_DIR, Reason, Trash, TrashId, ready_folder};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::place::{PlaceError, place_no_replace};

impl Trash {
    /// Where the item `id` is in its trash folder, when it is in the index and its folder is
    /// there.
    pub(crate) async fn entry_folder(&self, id: &str) -> Option<PathBuf> {
        let row = id.to_string();
        let root: String = self
            .db
            .call(move |c| {
                c.query_row("SELECT root FROM trash_items WHERE id = ?1", [row], |r| {
                    r.get(0)
                })
                .optional()
            })
            .await
            .ok()
            .flatten()?;
        let folder = PathBuf::from(root).join(FILES_DIR).join(id);
        let at = folder.clone();
        let is_dir = tokio::task::spawn_blocking(move || {
            fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir())
        })
        .await
        .unwrap_or(false);
        is_dir.then_some(folder)
    }

    /// Moves the file at `rel` under the folder `top` into the trash item `entry`, at `rel`
    /// under it. Without `entry`, or when it is no longer in the trash, a new item for `top` is
    /// made first: written to the index before its folder is made, like [`Trash::put`]. `rel`
    /// must be checked already (not empty, no `.` or `..` parts).
    pub(crate) async fn put_part(
        &self,
        top: &Path,
        rel: &str,
        entry: Option<&str>,
    ) -> Result<TrashId, ItemError> {
        let found = match entry {
            Some(id) => self.entry_folder(id).await.map(|f| (id.to_string(), f)),
            None => None,
        };
        let made = found.is_none();
        let (id, folder) = match found {
            Some(found) => found,
            None => self.new_entry(top).await?,
        };
        let new_folder = folder.clone();
        let (from, to) = (
            rel.split('/')
                .fold(top.to_path_buf(), |p, part| p.join(part)),
            rel.split('/').fold(folder, |p, part| p.join(part)),
        );
        let moved = tokio::task::spawn_blocking(move || {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|e| ItemError::from_io(&e))?;
            }
            match place_no_replace(&from, &to) {
                Ok(()) => Ok(()),
                Err(PlaceError::Io(e)) => Err(ItemError::from_io(&e)),
                Err(PlaceError::Exists) => Err(ItemError::new(
                    ItemCode::Failed,
                    "An item with this name is already in the trash item.",
                )),
            }
        })
        .await
        .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))
        .and_then(|r| r);
        if let Err(e) = moved {
            // An item made for this file alone would stay in the trash empty.
            if made {
                let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(new_folder)).await;
                self.take_back(&id).await;
            }
            return Err(e);
        }
        self.changed();
        Ok(id)
    }

    /// A new, empty trash item for the folder `top`: its id and its folder.
    async fn new_entry(&self, top: &Path) -> Result<(TrashId, PathBuf), ItemError> {
        let roots = self.roots().await?;
        let root = {
            let (top, data_dir, home) =
                (top.to_path_buf(), self.data_dir.clone(), self.home.clone());
            let (volumes, tag) = (self.volumes.clone(), self.tag.clone());
            tokio::task::spawn_blocking(move || {
                ready_folder(&*volumes, &data_dir, home.as_deref(), &tag, &roots, &top)
            })
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))??
        };
        self.register_root(&root).await?;
        let id = self.insert_row(top, &root, "dir", Reason::Deleted).await?;
        let folder = root.join(FILES_DIR).join(&id);
        let at = folder.clone();
        let made = tokio::task::spawn_blocking(move || fs::create_dir(&at))
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))
            .and_then(|r| r.map_err(|e| ItemError::from_io(&e)));
        if let Err(e) = made {
            self.take_back(&id).await;
            return Err(e);
        }
        Ok((id, folder))
    }
}
