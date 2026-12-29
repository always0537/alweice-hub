//! Writing a whole file the user edits here, whatever part of the web app the edit comes from: into
//! the file a link leads to, only over the content the edit was made to (ADR-40-3), one write of a
//! file at a time, and never half of it. A caller finds the file ([`Target::of`]), checks that the
//! Hub does not keep it to itself, takes its turn ([`Turns::turn`]) and calls [`write`] or
//! [`remove`].

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use axum::http::StatusCode;
use hub_base::error::ApiError;
use hub_base::ids::new_hex_id;
use hub_base::log::Log;
use hub_platform::{ReplacePaths, Replaced};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::OwnedMutexGuard;

use super::manage::errors::{ItemCode, ItemError};
use super::manage::names;
use super::manage::place::{PartFile, PlaceError, edited_name, place_no_replace, with_room};
use super::manage::protect::{Protected, path_locked};
use super::transfer::target::hex;
use super::{FileError, millis};

#[cfg(test)]
mod tests;

/// In the data folder: the copies of files whose own folder takes no new file, while they are
/// written to.
const FAR_COPIES: &str = "edit-backups";
/// Older than any save still running: a part file this old was left by a core that stopped.
const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);
/// As many links as Linux follows in one path.
const MAX_LINKS: usize = 40;

/// What a write needs besides the file.
pub struct Ctx {
    pub protected: Protected,
    pub data_dir: PathBuf,
    pub log: Log,
    /// The most bytes the file may hold now: more is `TOO_BIG`.
    pub limit: u64,
}

/// The file as this write left it.
#[derive(Debug, Serialize)]
pub struct Saved {
    pub hash: String,
    pub size: usize,
    pub mtime: i64,
}

/// Writes what `make_content` gives to `target`, if its content is still the one of hash `base`
/// (`None`: there should be no file, and it is made with the folders above it). `make_content` gets
/// the bytes the file has now. A file that is made gets the permission bits `new_mode` on Linux
/// (`None`: those any new file gets); one that is there keeps its own. Call it while holding the
/// file's turn.
pub fn write(
    ctx: &Ctx,
    target: &Target,
    base: Option<&str>,
    new_mode: Option<u32>,
    make_content: impl FnOnce(Option<&[u8]>) -> Result<Vec<u8>, ApiError>,
) -> Result<Saved, ApiError> {
    let saved = match (base, target.exists) {
        (Some(base), true) => replace(ctx, base, &target.path, make_content),
        (None, false) => make(ctx, &target.path, new_mode, make_content),
        (Some(_), false) => Err(ItemError::gone().into_api()),
        (None, true) => Err(changed()),
    }?;
    remove_leftovers(&target.path);
    Ok(saved)
}

/// Deletes the file at `target` (what a link leads to, not the link), if its content is still the
/// one of hash `base`. Call it while holding the file's turn.
pub fn remove(ctx: &Ctx, target: &Target, base: &str) -> Result<(), ApiError> {
    if !target.exists {
        return Err(ItemError::gone().into_api());
    }
    let target = &target.path;
    if let Some(lock) = ctx.protected.inside_lock_kind(target) {
        return Err(path_locked(lock));
    }
    let (old, read_as) = read_now(ctx, target)?;
    if hash(&old) != base {
        return Err(changed());
    }
    // A file marked read-only stays, as it does in a write, though its folder would let it go.
    let opened = File::options().write(true).open(target);
    drop(opened.map_err(|e| io_error(&e))?);
    if !fs::metadata(target).is_ok_and(|now| looks_same(&now, &read_as)) {
        return Err(changed());
    }
    fs::remove_file(target).map_err(|e| io_error(&e))
}

/// What the file at `target` holds, and what it was like when that was read.
fn read_now(ctx: &Ctx, target: &Path) -> Result<(Vec<u8>, Metadata), ApiError> {
    // Looked at before it is opened: opening a FIFO waits for a writer.
    if !fs::metadata(target).map_err(|e| io_error(&e))?.is_file() {
        return Err(FileError::NotAFile.into_api());
    }
    let mut file = File::open(target).map_err(|e| io_error(&e))?;
    let read_as = file.metadata().map_err(|e| io_error(&e))?;
    let bytes = read_at_most(&mut file, ctx.limit)
        .map_err(|e| io_error(&e))?
        .ok_or_else(too_big)?;
    Ok((bytes, read_as))
}

pub fn changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "CHANGED",
        "The file is not as it was when it was read.",
    )
}

pub(crate) fn too_big() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "TOO_BIG",
        "This file is too big to edit.",
    )
}

/// The whole file, or `None` once more than `limit` bytes came: it may be growing.
pub fn read_at_most(file: &mut File, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// SHA-256 as lowercase hex.
pub fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn io_error(e: &io::Error) -> ApiError {
    ItemError::from_io(e).into_api()
}

/// Where a path leads once every link in it is followed.
pub struct Target {
    pub path: PathBuf,
    exists: bool,
}

impl Target {
    /// A link whose file is gone leads to where that file was, so it can be made again.
    pub fn of(path: &Path) -> Result<Target, ApiError> {
        let mut path = path.to_path_buf();
        for _ in 0..MAX_LINKS {
            match fs::canonicalize(&path) {
                Ok(path) => return Ok(Target { path, exists: true }),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) => {}
                Err(e) => return Err(io_error(&e)),
            }
            let next = match (fs::read_link(&path), path.parent()) {
                (Ok(to), Some(parent)) => parent.join(to),
                _ => resolve_missing(&path),
            };
            if next == path {
                return Ok(Target {
                    path,
                    exists: false,
                });
            }
            path = next;
        }
        Err(ItemError::new(ItemCode::Failed, "Too many links.").into_api())
    }
}

/// `path` with the part of it that exists resolved. Nothing under a missing folder is a link, so
/// `..` there only takes the part before it off.
fn resolve_missing(path: &Path) -> PathBuf {
    let Some((above, found)) = path
        .ancestors()
        .skip(1)
        .find_map(|above| Some((above, fs::canonicalize(above).ok()?)))
    else {
        return path.to_path_buf();
    };
    let rest = path.strip_prefix(above).unwrap_or(Path::new(""));
    rest.components().fold(found, |mut at, part| {
        match part {
            Component::ParentDir => {
                at.pop();
            }
            part => at.push(part),
        }
        at
    })
}

fn saved(path: &Path, content: &[u8]) -> Result<Saved, ApiError> {
    let meta = fs::metadata(path).map_err(|e| io_error(&e))?;
    Ok(Saved {
        hash: hash(content),
        size: content.len(),
        mtime: millis(meta.modified()),
    })
}

/// Deletes what stopped saves of the file at `target` left beside it. What cannot be deleted stays:
/// this write is done either way.
fn remove_leftovers(target: &Path) {
    let Some(folder) = target.parent() else {
        return;
    };
    // As a part file has it: a long name is cut short there.
    let Ok(part) = part_beside(target) else {
        return;
    };
    let part_name = part
        .path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let name = edited_name(&part_name);
    let Ok(items) = fs::read_dir(folder) else {
        return;
    };
    let now = SystemTime::now();
    for item in items.filter_map(Result::ok) {
        let is_old = |meta: Metadata| {
            let age = meta
                .modified()
                .ok()
                .and_then(|t| now.duration_since(t).ok());
            meta.is_file() && age.is_some_and(|age| age > LEFTOVER_AGE)
        };
        if name.is_some()
            && edited_name(&item.file_name().to_string_lossy()) == name
            && item.metadata().is_ok_and(is_old)
        {
            let _ = fs::remove_file(item.path());
        }
    }
}

/// `<name>.alweice-backup-<random>`, a long name cut short.
fn copy_name(target: &Path) -> OsString {
    let end = format!(".alweice-backup-{}", new_hex_id());
    let name = target.file_name().unwrap_or_default();
    let mut name = with_room(hub_platform::host_os(), name, end.len());
    name.push(end);
    name
}

/// A new name beside `target` of the kind the lists leave out.
fn part_beside(target: &Path) -> Result<PartFile, ApiError> {
    PartFile::beside_edited(target).ok_or_else(|| FileError::NotAFile.into_api())
}

/// Saves into the file at `target`, if its content is the one of hash `base`.
fn replace(
    ctx: &Ctx,
    base: &str,
    target: &Path,
    make_content: impl FnOnce(Option<&[u8]>) -> Result<Vec<u8>, ApiError>,
) -> Result<Saved, ApiError> {
    let (old, read_as) = read_now(ctx, target)?;
    if hash(&old) != base {
        return Err(changed());
    }
    let content = make_content(Some(&old))?;

    let temp = part_beside(target)?;
    // Not a `PartFile` for as long as it is in use: for a moment it is the old content.
    let aside = part_beside(target)?.path().to_path_buf();
    let copy = copy_name(target);
    let (copy, far_copy) = (
        target.with_file_name(&copy),
        ctx.data_dir.join(FAR_COPIES).join(&copy),
    );
    let replaced = hub_platform::replace_contents(
        target,
        &content,
        &ReplacePaths {
            temp: temp.path(),
            aside: &aside,
            copy: &copy,
            far_copy: &far_copy,
        },
        &|| fs::metadata(target).is_ok_and(|now| looks_same(&now, &read_as)),
    );
    if replaced.is_err()
        && let Some(kept) = [&copy, &far_copy].into_iter().find(|p| p.exists())
    {
        ctx.log.error(&format!(
            "save {}: failed half way; the old content is in {}",
            target.display(),
            kept.display()
        ));
    }
    match replaced.map_err(|e| io_error(&e))? {
        Replaced::Done => saved(target, &content),
        Replaced::Changed => Err(changed()),
    }
}

fn looks_same(a: &Metadata, b: &Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// Makes the file at `target`, with the folders above it, unless something is there by then.
fn make(
    ctx: &Ctx,
    target: &Path,
    mode: Option<u32>,
    make_content: impl FnOnce(Option<&[u8]>) -> Result<Vec<u8>, ApiError>,
) -> Result<Saved, ApiError> {
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(FileError::NotAFile.into_api());
    };
    names::check(hub_platform::host_os(), &name.to_string_lossy())
        .map_err(|_| ApiError::bad_request("A file cannot have this name here."))?;
    let content = make_content(None)?;
    fs::create_dir_all(folder).map_err(|e| match ItemError::from_io(&e) {
        // Windows says so of a folder that would be inside a file.
        gone if gone.code == ItemCode::ItemGone => {
            ItemError::new(ItemCode::Failed, e.to_string()).into_api()
        }
        other => other.into_api(),
    })?;
    // Again, now that the folder is there: a link may have been put in the way meanwhile.
    if let Some(lock) = ctx.protected.inside_lock_kind(target) {
        return Err(path_locked(lock));
    }
    let temp = part_beside(target)?;
    let made = match mode {
        Some(mode) => hub_platform::create_new_with_mode(temp.path(), mode),
        // Made as any new file is, so it gets the permissions one gets here.
        None => File::create_new(temp.path()),
    };
    let written = made.and_then(|mut file| {
        file.write_all(&content)?;
        file.sync_all()
    });
    written.map_err(|e| io_error(&e))?;
    match place_no_replace(temp.path(), target) {
        Ok(()) => temp.keep(),
        Err(PlaceError::Exists) => return Err(changed()),
        Err(PlaceError::Io(e)) => return Err(io_error(&e)),
    }
    saved(target, &content)
}

/// Lets one write at a time at each file, by its resolved path.
#[derive(Default)]
pub struct Turns {
    files: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub struct Turn {
    turns: Arc<Turns>,
    key: String,
    /// `None` only while it is dropped.
    held: Option<OwnedMutexGuard<()>>,
}

impl Turns {
    pub async fn turn(self: &Arc<Self>, key: String) -> Turn {
        let file = self.files().entry(key.clone()).or_default().clone();
        Turn {
            held: Some(file.lock_owned().await),
            turns: self.clone(),
            key,
        }
    }

    fn files(&self) -> MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(super) fn kept(&self) -> usize {
        self.files().len()
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut files = self.turns.files();
        self.held = None;
        // Whoever waits for it holds it too.
        if files
            .get(&self.key)
            .is_some_and(|f| Arc::strong_count(f) == 1)
        {
            files.remove(&self.key);
        }
    }
}
