//! Never `std::fs::rename` here: it replaces what is at the new name.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hub_base::ids::new_hex_id;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::Os;
use super::errors::{ItemCode, ItemError};
use super::names;

#[derive(Debug)]
pub enum PlaceError {
    Exists,
    Io(io::Error),
}

pub fn place_no_replace(from: &Path, to: &Path) -> Result<(), PlaceError> {
    hub_platform::rename_no_replace(from, to).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => PlaceError::Exists,
        _ => PlaceError::Io(e),
    })
}

#[async_trait::async_trait]
pub(crate) trait Replacer: Send + Sync {
    async fn replace_out(&self, path: &Path) -> Result<(), ItemError>;
}

pub(crate) enum OnExists<'a> {
    Fail,
    KeepBoth,
    ReplaceVia(&'a dyn Replacer),
}

const KEEP_BOTH_TRIES: usize = 10_000;

/// The longest name most file systems take: bytes on Linux, UTF-16 units on Windows.
const MAX_NAME: usize = 255;

pub(crate) fn with_room(os: Os, name: &OsStr, more: usize) -> OsString {
    let length = |text: &str| match os {
        Os::Windows => text.encode_utf16().count(),
        Os::Linux => text.len(),
    };
    let mut start = name.to_string_lossy().into_owned();
    if length(&start) + more <= MAX_NAME {
        return name.to_os_string();
    }
    while length(&start) + more > MAX_NAME {
        start.pop();
    }
    start.into()
}

pub(crate) fn edited_name(name: &str) -> Option<&str> {
    let (edited, id) = name.strip_prefix('.')?.rsplit_once(".alweice-edit-")?;
    let is_id = id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    (is_id && !edited.is_empty()).then_some(edited)
}

pub(crate) struct PartFile {
    path: PathBuf,
    placed: bool,
}

impl PartFile {
    pub(crate) fn beside(dest: &Path) -> Option<PartFile> {
        PartFile::named(dest, "part")
    }

    pub(crate) fn beside_edited(dest: &Path) -> Option<PartFile> {
        PartFile::named(dest, "edit")
    }

    fn named(dest: &Path, what: &str) -> Option<PartFile> {
        let (parent, name) = (dest.parent()?, dest.file_name()?);
        let end = format!(".alweice-{what}-{}", new_hex_id());
        let mut part_name = OsString::from(".");
        part_name.push(with_room(hub_platform::host_os(), name, 1 + end.len()));
        part_name.push(end);
        Some(PartFile {
            path: parent.join(part_name),
            placed: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn keep(mut self) {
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

pub(crate) async fn write_part_then_place(
    dest: &Path,
    mut body: impl AsyncRead + Unpin + Send,
    expected: Option<u64>,
    on_exists: OnExists<'_>,
) -> Result<PathBuf, ItemError> {
    let Some(part) = PartFile::beside(dest) else {
        return Err(ItemError::new(ItemCode::Failed, "This is not a file name."));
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

    let placed = place_part(&part.path, dest, on_exists).await?;
    part.keep();
    Ok(placed)
}

pub(crate) async fn place_part(
    part: &Path,
    dest: &Path,
    on_exists: OnExists<'_>,
) -> Result<PathBuf, ItemError> {
    match on_exists {
        OnExists::Fail => place_blocking(part, dest).await,
        OnExists::KeepBoth => {
            let (from, to) = (part.to_path_buf(), dest.to_path_buf());
            tokio::task::spawn_blocking(move || place_keeping_both(&from, &to, false))
                .await
                .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))?
        }
        OnExists::ReplaceVia(replacer) => match place_blocking(part, dest).await {
            Err(e) if e.code == ItemCode::SkippedNewConflict => {
                match replacer.replace_out(dest).await {
                    Ok(())
                    | Err(ItemError {
                        code: ItemCode::ItemGone,
                        ..
                    }) => {}
                    Err(e) => return Err(e),
                }
                place_blocking(part, dest).await
            }
            other => other,
        },
    }
}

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

pub(crate) fn place_keeping_both(
    from: &Path,
    to: &Path,
    is_dir: bool,
) -> Result<PathBuf, ItemError> {
    let (Some(parent), Some(name)) = (to.parent(), to.file_name()) else {
        return Err(ItemError::new(ItemCode::Failed, "This is not a file name."));
    };
    let name = name.to_string_lossy().into_owned();
    // The file system may not show a name it just said is taken.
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
        target = parent.join(names::keep_both(&name, is_dir, &taken));
    }
    Err(ItemError::new(
        ItemCode::Failed,
        "No free name was found for this item.",
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub rel: String,
    pub kind: EntryKind,
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A Windows junction too.
    Link,
    Other,
}

pub fn walk_no_follow(root: &Path) -> impl Iterator<Item = io::Result<Entry>> {
    walk_no_follow_with_paths(root).map(|r| r.map_err(|(path, e)| with_path(&path, e)))
}

pub(crate) fn walk_no_follow_with_paths(
    root: &Path,
) -> impl Iterator<Item = Result<Entry, (PathBuf, io::Error)>> {
    Walk {
        pending: vec![Pending::Item {
            path: root.to_path_buf(),
            rel: String::new(),
        }],
    }
}

enum Pending {
    Item { path: PathBuf, rel: String },
    Failed(PathBuf, io::Error),
}

struct Walk {
    pending: Vec<Pending>,
}

impl Walk {
    fn visit(&mut self, path: PathBuf, rel: String) -> Result<Entry, (PathBuf, io::Error)> {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => return Err((path, e)),
        };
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
                Err(e) => self.pending.push(Pending::Failed(path.clone(), e)),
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

pub fn children(dir: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name()))
        .collect()
}

fn with_path(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

impl Iterator for Walk {
    type Item = Result<Entry, (PathBuf, io::Error)>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.pending.pop()? {
            Pending::Failed(path, e) => Some(Err((path, e))),
            Pending::Item { path, rel } => Some(self.visit(path, rel)),
        }
    }
}

#[cfg(test)]
mod tests;
