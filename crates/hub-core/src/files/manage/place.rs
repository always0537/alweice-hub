//! Putting an item at its name without replacing what is there (I4b), and walking a tree
//! without following links. Nothing here renames with `std::fs::rename`, which replaces.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::errors::{ItemCode, ItemError};
use super::names;
use crate::ids::new_hex_id;

#[derive(Debug)]
pub(crate) enum PlaceError {
    /// Something is at the new name; nothing was moved.
    Exists,
    Io(io::Error),
}

/// Moves `from` to `to` when nothing is at `to`. Both must be on one drive.
pub(crate) fn place_no_replace(from: &Path, to: &Path) -> Result<(), PlaceError> {
    hub_platform::rename_no_replace(from, to).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => PlaceError::Exists,
        _ => PlaceError::Io(e),
    })
}

/// What takes an item out of the way so a new one can have its name.
#[async_trait::async_trait]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) trait Replacer: Send + Sync {
    /// Moves what is at `path` out of the way (S2: into the trash as `Replaced`).
    async fn replace_out(&self, path: &Path) -> Result<(), ItemError>;
}

/// What [`write_part_then_place`] does when something already has the name.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) enum OnExists<'a> {
    /// Leaves it and fails with `SKIPPED_NEW_CONFLICT`.
    Fail,
    /// Takes the next free `name (n)`.
    KeepBoth,
    /// Has the replacer move it away first.
    ReplaceVia(&'a dyn Replacer),
}

/// How many `name (n)` are tried before giving up, so a folder that keeps filling up (or a file
/// system that says every name is taken) cannot keep the loop going.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
const KEEP_BOTH_TRIES: usize = 10_000;

/// Deletes the part file it holds when dropped, unless [`PartFile::keep`] says it was placed: a
/// failed write, and a request whose future is dropped half way, leave nothing behind.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
struct PartFile {
    path: PathBuf,
    placed: bool,
}

impl PartFile {
    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    fn keep(mut self) {
        self.placed = true;
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if !self.placed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Writes `body` to a part file beside `dest` (`.<name>.alweice-part-<random>`), then puts it
/// at `dest`, or where `on_exists` says when the name is taken. `dest`'s folder must exist.
/// With `expected`, the body must be exactly that long. Returns where the file was put; on any
/// failure the part file is gone.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) async fn write_part_then_place(
    dest: &Path,
    mut body: impl AsyncRead + Unpin + Send,
    expected: Option<u64>,
    on_exists: OnExists<'_>,
) -> Result<PathBuf, ItemError> {
    let (Some(parent), Some(name)) = (dest.parent(), dest.file_name()) else {
        return Err(ItemError::new(ItemCode::Failed, "This is not a file name."));
    };
    let mut part_name = OsString::from(".");
    part_name.push(name);
    part_name.push(format!(".alweice-part-{}", new_hex_id()));
    let part = PartFile {
        path: parent.join(part_name),
        placed: false,
    };
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part.path)
        .await
        .map_err(|e| ItemError::from_io(&e))?;
    copy_exact(&mut body, &mut file, expected).await?;
    file.flush().await.map_err(|e| ItemError::from_io(&e))?;
    // Closed before the rename: Windows will not rename a file that is still open.
    drop(file.into_std().await);

    let placed = match on_exists {
        OnExists::Fail => place_blocking(&part.path, dest).await?,
        OnExists::KeepBoth => {
            let (from, to) = (part.path.clone(), dest.to_path_buf());
            tokio::task::spawn_blocking(move || place_keeping_both(&from, &to))
                .await
                .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))??
        }
        OnExists::ReplaceVia(replacer) => match place_blocking(&part.path, dest).await {
            Err(e) if e.code == ItemCode::SkippedNewConflict => {
                replacer.replace_out(dest).await?;
                place_blocking(&part.path, dest).await?
            }
            other => other?,
        },
    };
    part.keep();
    Ok(placed)
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
async fn copy_exact(
    body: &mut (impl AsyncRead + Unpin + Send),
    file: &mut tokio::fs::File,
    expected: Option<u64>,
) -> Result<(), ItemError> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = body
            .read(&mut buf)
            .await
            .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if expected.is_some_and(|want| written > want) {
            return Err(ItemError::size_mismatch());
        }
        file.write_all(&buf[..n])
            .await
            .map_err(|e| ItemError::from_io(&e))?;
    }
    if expected.is_some_and(|want| written != want) {
        return Err(ItemError::size_mismatch());
    }
    Ok(())
}

/// `from` put at `to`; a taken name is `SKIPPED_NEW_CONFLICT`.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
async fn place_blocking(from: &Path, to: &Path) -> Result<PathBuf, ItemError> {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    tokio::task::spawn_blocking(move || match place_no_replace(&from, &to) {
        Ok(()) => Ok(to),
        Err(PlaceError::Exists) => Err(ItemError::skipped_new_conflict()),
        Err(PlaceError::Io(e)) => Err(ItemError::from_io(&e)),
    })
    .await
    .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))?
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
fn place_keeping_both(from: &Path, to: &Path) -> Result<PathBuf, ItemError> {
    let (Some(parent), Some(name)) = (to.parent(), to.file_name()) else {
        return Err(ItemError::new(ItemCode::Failed, "This is not a file name."));
    };
    let name = name.to_string_lossy().into_owned();
    // Names found taken while placing; the file system may not show them yet, or they may be
    // gone again, so they are skipped either way.
    let mut collided: Vec<String> = Vec::new();
    let mut target = to.to_path_buf();
    for _ in 0..KEEP_BOTH_TRIES {
        match place_no_replace(from, &target) {
            Ok(()) => return Ok(target),
            Err(PlaceError::Io(e)) => return Err(ItemError::from_io(&e)),
            Err(PlaceError::Exists) => {}
        }
        if let Some(n) = target.file_name() {
            collided.push(n.to_string_lossy().into_owned());
        }
        let taken = |c: &str| {
            collided.iter().any(|t| t == c) || fs::symlink_metadata(parent.join(c)).is_ok()
        };
        target = parent.join(names::keep_both(&name, false, &taken));
    }
    Err(ItemError::new(
        ItemCode::Failed,
        "No free name was found for this item.",
    ))
}

/// One item met by [`walk_no_follow`].
#[derive(Debug, Clone, PartialEq, Eq)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) struct Entry {
    pub path: PathBuf,
    /// The path under the root, `/` between parts; empty for the root itself.
    pub rel: String,
    pub kind: EntryKind,
    /// The item's own size; 0 for a folder.
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) enum EntryKind {
    File,
    Dir,
    /// A link (a Windows junction too), never followed.
    Link,
    /// A FIFO, a socket or a device.
    Other,
}

/// Every item under `root`, `root` first: depth first, each folder before what is in it, each
/// level in name order. Links are items of their own and are not followed. A folder that
/// cannot be read gives an error right after its own entry, and the walk goes on.
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) fn walk_no_follow(root: &Path) -> impl Iterator<Item = io::Result<Entry>> {
    Walk {
        pending: vec![Pending::Item {
            path: root.to_path_buf(),
            rel: String::new(),
        }],
    }
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
enum Pending {
    Item { path: PathBuf, rel: String },
    Failed(io::Error),
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
struct Walk {
    /// What is left, the next item last.
    pending: Vec<Pending>,
}

impl Walk {
    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    fn visit(&mut self, path: PathBuf, rel: String) -> io::Result<Entry> {
        let meta = fs::symlink_metadata(&path).map_err(|e| with_path(&path, e))?;
        let ft = meta.file_type();
        let kind = if ft.is_symlink() {
            EntryKind::Link
        } else if ft.is_dir() {
            EntryKind::Dir
        } else if ft.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        if kind == EntryKind::Dir {
            match children(&path) {
                Ok(mut found) => {
                    found.sort();
                    for name in found.into_iter().rev() {
                        let child_rel = if rel.is_empty() {
                            name.to_string_lossy().into_owned()
                        } else {
                            format!("{rel}/{}", name.to_string_lossy())
                        };
                        self.pending.push(Pending::Item {
                            path: path.join(&name),
                            rel: child_rel,
                        });
                    }
                }
                Err(e) => self.pending.push(Pending::Failed(with_path(&path, e))),
            }
        }
        let len = if kind == EntryKind::Dir {
            0
        } else {
            meta.len()
        };
        Ok(Entry {
            path,
            rel,
            kind,
            len,
        })
    }
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
fn children(dir: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name()))
        .collect()
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
fn with_path(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

impl Iterator for Walk {
    type Item = io::Result<Entry>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.pending.pop()? {
            Pending::Failed(e) => Some(Err(e)),
            Pending::Item { path, rel } => Some(self.visit(path, rel)),
        }
    }
}

#[cfg(test)]
mod tests;
