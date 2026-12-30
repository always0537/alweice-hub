pub(crate) mod api;
pub(crate) mod cleanup;
pub(crate) mod delete;
pub(crate) mod events;
pub(crate) mod merge;
pub(crate) mod part;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::log::Log;
use sha2::{Digest, Sha256};

use self::events::{Publish, TrashEvents};
use super::manage::errors::{ItemCode, ItemError};
use super::manage::place::{PlaceError, Replacer, place_no_replace, walk_no_follow};
use super::manage::protect::{Protected, trash_roots};

pub(crate) type TrashId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Deleted,
    Replaced,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Reason::Deleted => "deleted",
            Reason::Replaced => "replaced",
        }
    }
}

pub(crate) const KEEP_SECS: i64 = 30 * 86_400;

pub(crate) fn oldest_kept(now: i64) -> i64 {
    (now - KEEP_SECS) * 1000
}

const DATA_TRASH: &str = "trash";
pub(crate) const FILES_DIR: &str = "files";

pub(crate) trait Volumes: Send + Sync {
    fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume>;
}

pub(crate) struct RealVolumes;

impl Volumes for RealVolumes {
    fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume> {
        hub_platform::volume_of(path)
    }
}

pub(crate) struct Trash {
    db: Db,
    clock: Arc<dyn Clock>,
    data_dir: PathBuf,
    home: Option<PathBuf>,
    tag: String,
    volumes: Arc<dyn Volumes>,
    events: TrashEvents,
    log: Log,
}

struct Found {
    root: PathBuf,
    kind: &'static str,
}

impl Trash {
    pub(crate) fn new(
        db: Db,
        clock: Arc<dyn Clock>,
        data_dir: PathBuf,
        home: Option<PathBuf>,
        volumes: Arc<dyn Volumes>,
        publish: Publish,
        log: Log,
    ) -> Arc<Trash> {
        let tag = hub_tag(&data_dir);
        Arc::new(Trash {
            db,
            clock,
            data_dir,
            home,
            tag,
            volumes,
            events: TrashEvents::start(publish),
            log,
        })
    }

    pub(crate) fn volumes(&self) -> &Arc<dyn Volumes> {
        &self.volumes
    }

    pub(crate) fn changed(&self) {
        self.events.changed();
    }

    pub(crate) async fn put(&self, path: &Path, reason: Reason) -> Result<TrashId, ItemError> {
        let roots = self.roots().await?;
        let found = {
            let (path, data_dir, home) =
                (path.to_path_buf(), self.data_dir.clone(), self.home.clone());
            let volumes = self.volumes.clone();
            let tag = self.tag.clone();
            tokio::task::spawn_blocking(move || {
                let protected =
                    Protected::new(hub_platform::host_os(), &data_dir, home.as_deref(), &roots);
                if let Some(lock) = protected.item_lock(&path) {
                    return Err(ItemError::new(ItemCode::PathLocked, lock.message()));
                }
                let meta = fs::symlink_metadata(&path).map_err(|e| ItemError::from_io(&e))?;
                let kind = if meta.is_dir() { "dir" } else { "file" };
                let root =
                    ready_folder(&*volumes, &data_dir, home.as_deref(), &tag, &roots, &path)?;
                Ok(Found { root, kind })
            })
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))??
        };
        self.register_root(&found.root).await?;
        let id = self
            .insert_row(path, &found.root, found.kind, reason)
            .await?;

        let dest = found.root.join(FILES_DIR).join(&id);
        let moved = {
            let (from, to) = (path.to_path_buf(), dest.clone());
            tokio::task::spawn_blocking(move || match place_no_replace(&from, &to) {
                Ok(()) => Ok(()),
                Err(PlaceError::Io(e)) => Err(ItemError::from_io(&e)),
                Err(PlaceError::Exists) => Err(ItemError::new(
                    ItemCode::Failed,
                    "An item with this id is already in the trash.",
                )),
            })
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))
            .and_then(|r| r)
        };
        if let Err(e) = moved {
            self.take_back(&id).await;
            return Err(e);
        }
        self.count_size(&id, dest);
        self.changed();
        Ok(id)
    }

    async fn roots(&self) -> Result<Vec<PathBuf>, ItemError> {
        self.db
            .call(|c| trash_roots(c))
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e))
    }

    async fn register_root(&self, root: &Path) -> Result<(), ItemError> {
        let root_text = root.to_string_lossy().into_owned();
        self.db
            .call(move |c| {
                c.execute(
                    "INSERT OR IGNORE INTO trash_roots (root) VALUES (?1)",
                    [root_text],
                )
            })
            .await
            .map(|_| ())
            .map_err(|_| ItemError::no_trash())
    }

    async fn insert_row(
        &self,
        path: &Path,
        root: &Path,
        kind: &'static str,
        reason: Reason,
    ) -> Result<TrashId, ItemError> {
        let now = self.clock.now();
        let id = new_id(now);
        let original = path.to_string_lossy().into_owned();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| original.clone());
        let (row, root) = (id.clone(), root.to_string_lossy().into_owned());
        self.db
            .call(move |c| {
                c.execute(
                    "INSERT INTO trash_items (id, root, original, name, kind, size, at, reason)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
                    rusqlite::params![row, root, original, name, kind, now * 1000, reason.as_str()],
                )
            })
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e))?;
        Ok(id)
    }

    async fn take_back(&self, id: &str) {
        let row = id.to_string();
        if let Err(db) = self
            .db
            .call(move |c| c.execute("DELETE FROM trash_items WHERE id = ?1", [row]))
            .await
        {
            self.log
                .error(&format!("Could not take back the trash row {id}: {db}"));
        }
    }

    pub(crate) fn can_hold(&self, path: &Path) -> bool {
        let Ok(root) = trash_folder(
            &*self.volumes,
            &self.data_dir,
            self.home.as_deref(),
            &self.tag,
            path,
        ) else {
            return false;
        };
        match fs::symlink_metadata(&root) {
            Ok(meta) => meta.is_dir(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => root
                .parent()
                .and_then(|p| fs::symlink_metadata(p).ok())
                .is_some_and(|m| m.is_dir()),
            Err(_) => false,
        }
    }

    pub(crate) fn count_size(&self, id: &str, at: PathBuf) {
        let (db, events, log, id) = (
            self.db.clone(),
            self.events.clone(),
            self.log.clone(),
            id.to_string(),
        );
        tokio::spawn(async move {
            let size = tokio::task::spawn_blocking(move || {
                walk_no_follow(&at)
                    .filter_map(Result::ok)
                    .map(|e| e.len)
                    .sum::<u64>()
            })
            .await;
            let Ok(size) = size else { return };
            let size = i64::try_from(size).unwrap_or(i64::MAX);
            match db
                .call(move |c| {
                    c.execute(
                        "UPDATE trash_items SET size = ?1 WHERE id = ?2",
                        rusqlite::params![size, id],
                    )
                })
                .await
            {
                Ok(0) => {}
                Ok(_) => events.changed(),
                Err(e) => log.error(&format!("Could not save a trash item's size: {e}")),
            }
        });
    }
}

#[async_trait::async_trait]
impl Replacer for Trash {
    async fn replace_out(&self, path: &Path) -> Result<(), ItemError> {
        self.put(path, Reason::Replaced).await.map(|_| ())
    }
}

fn hub_tag(data_dir: &Path) -> String {
    let digest = Sha256::digest(hub_platform::dir_key(data_dir).as_bytes());
    digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn new_id(now: i64) -> TrashId {
    let ms = u64::try_from(now.saturating_mul(1000)).unwrap_or(0);
    ulid::Ulid::from_parts(ms, rand::random::<u128>()).to_string()
}

fn trash_folder(
    volumes: &dyn Volumes,
    data_dir: &Path,
    home: Option<&Path>,
    tag: &str,
    path: &Path,
) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("a drive root has no trash"))?;
    let volume = volumes.volume_of(parent)?;
    if volumes.volume_of(data_dir)?.id == volume.id {
        return Ok(data_dir.join(DATA_TRASH));
    }
    let name = format!(".alweice-trash-{tag}");
    if let Some(home) = home
        && volumes.volume_of(home)?.id == volume.id
    {
        return Ok(home.join(name));
    }
    Ok(volume.root.join(name))
}

fn ready_folder(
    volumes: &dyn Volumes,
    data_dir: &Path,
    home: Option<&Path>,
    tag: &str,
    roots: &[PathBuf],
    path: &Path,
) -> Result<PathBuf, ItemError> {
    let root =
        trash_folder(volumes, data_dir, home, tag, path).map_err(|_| ItemError::no_trash())?;
    let ours = roots.contains(&root);
    set_up(&root, ours).map_err(|_| ItemError::no_trash())?;
    Ok(root)
}

/// The ACL of a trash folder this Hub made (`ours`) is not set again: Windows would pass it on
/// to the items in it, which must keep the ACL they came with for when they are restored.
fn set_up(root: &Path, ours: bool) -> io::Result<()> {
    let folder = fs::symlink_metadata(root).is_ok_and(|m| m.is_dir());
    if !(ours && folder) {
        hub_platform::create_trash_dir(root)?;
    }
    fs::create_dir_all(root.join(FILES_DIR))
}

pub fn remove_item(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        // A link to a folder is a folder entry on Windows, which `remove_file` refuses.
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    } else if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub(crate) const MAX_ITEMS: usize = 1000;

pub fn string_list<'a>(
    body: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Vec<&'a str>, hub_base::error::ApiError> {
    let list: Vec<&str> = body
        .get(key)
        .and_then(serde_json::Value::as_array)
        .and_then(|a| a.iter().map(serde_json::Value::as_str).collect())
        .ok_or_else(|| {
            hub_base::error::ApiError::bad_request(format!("\"{key}\" must be a list of strings."))
        })?;
    if list.len() > MAX_ITEMS {
        return Err(hub_base::error::ApiError::bad_request(format!(
            "At most {MAX_ITEMS} items at a time."
        )));
    }
    Ok(list)
}

#[cfg(test)]
mod tests;
