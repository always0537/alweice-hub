//! `PUT /api/files/edit`: edits made in the web app, written to the file they were made to and to
//! no other content (ADR-40-3), in a way that leaves the rest of the file alone (ADR-40-2).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use hub_platform::{ReplacePaths, Replaced};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use super::text::{ApplyError, Change, Eol, apply, convert_to_utf8, create, decode};
use super::{MAX_EDITED, check_encoding, hash, read_at_most, too_big};
use crate::auth::{Auth, allow_browser};
use crate::error::ApiError;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::names;
use crate::files::manage::place::{PartFile, PlaceError, edited_name, place_no_replace, with_room};
use crate::files::manage::protect::{Protected, path_locked, protected};
use crate::files::upload::{check_upload_headers, idle_limited};
use crate::files::view::read_text;
use crate::files::{FileError, millis, normalize_path};
use crate::ids::new_hex_id;
use crate::log::Log;
use crate::server::AppState;

/// In the data folder: the copies of files whose own folder takes no new file, while they are
/// written to.
const FAR_COPIES: &str = "edit-backups";
const UTF_8: &str = "utf-8";
/// Older than any save still running: a part file this old was left by a core that stopped.
const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);
/// As many links as Linux follows in one path.
const MAX_LINKS: usize = 40;

#[derive(Debug, Deserialize)]
struct SaveRequest {
    path: String,
    /// The hash of the content `changes` were made to; `null` when the file should be gone, and
    /// is made again.
    #[serde(deserialize_with = "present")]
    base: Option<String>,
    encoding: String,
    eol: Eol,
    changes: Vec<Change>,
    check: Check,
    /// The one change's `insert` is the whole text.
    #[serde(default)]
    full: bool,
    /// Only `utf-8`: the encoding the file is saved in from now on, without a byte order mark.
    convert: Option<String>,
    /// For a file that is made again; one that is there keeps its own.
    bom: Option<bool>,
}

/// `null` is one of the values, so leaving the key out is not the same.
fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(value)
}

/// What the text comes to with the changes in it: how many UTF-16 code units, and their 32-bit
/// FNV-1a, one step for each whole unit. The web app counts the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(super) struct Check {
    pub(super) length: usize,
    pub(super) sum: u32,
}

impl Check {
    pub(super) fn of(text: &str) -> Check {
        let start = Check {
            length: 0,
            sum: 2_166_136_261,
        };
        text.encode_utf16().fold(start, |c, unit| Check {
            length: c.length + 1,
            sum: (c.sum ^ u32::from(unit)).wrapping_mul(16_777_619),
        })
    }
}

impl SaveRequest {
    fn parse(body: &[u8]) -> Result<SaveRequest, ApiError> {
        let request: SaveRequest = serde_json::from_slice(body)
            .map_err(|e| ApiError::bad_request(format!("This is not a save: {e}.")))?;
        check_encoding(&request.encoding)?;
        if request.convert.as_deref().is_some_and(|to| to != UTF_8) {
            return Err(ApiError::bad_request("\"convert\" can only be utf-8."));
        }
        if request.full && request.changes.len() != 1 {
            return Err(ApiError::bad_request(
                "The whole text must be the only change.",
            ));
        }
        if request.base.is_none() {
            if !matches!(request.changes.as_slice(), [c] if (c.from, c.to) == (0, 0)) {
                return Err(ApiError::bad_request(
                    "A new file needs one change, from 0 to 0.",
                ));
            }
            if request.bom.is_none() {
                return Err(ApiError::bad_request("A new file needs \"bom\"."));
            }
        }
        Ok(request)
    }

    /// The bytes of the new content, given the ones the file has now (`None`: a file made again).
    /// Reading them back must give the text the browser shows.
    fn new_content(&self, old: Option<&[u8]>, log: &Log) -> Result<Vec<u8>, ApiError> {
        let (encoding, eol, changes) = (&self.encoding, self.eol, &self.changes);
        let to = self.convert.as_deref();
        // With either of these there is one change (`parse`).
        let whole = |bom: bool| {
            let bom = bom && to.is_none();
            create(&changes[0].insert, to.unwrap_or(encoding), bom, eol)
        };
        let content = match old {
            None => whole(self.bom == Some(true)),
            Some(old) => {
                let now = decode(old, Some(encoding));
                // Its bytes would be lost, or joined with what is put next to them.
                if !now.readable {
                    return Err(ApiError::bad_request(
                        "Part of this file cannot be read in this encoding.",
                    ));
                }
                if self.full {
                    whole(now.bom)
                } else if to.is_some() {
                    convert_to_utf8(old, encoding, eol, changes)
                } else {
                    apply(old, encoding, eol, changes)
                }
            }
        }
        .map_err(cannot_apply)?;
        if Check::of(&decode(&content, Some(to.unwrap_or(encoding))).text) != self.check {
            log.error(&format!(
                "save {}: the result is not what the browser has ({encoding}, {} changes); nothing was written",
                self.path,
                changes.len()
            ));
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "CHECK_FAILED",
                "The result is not what the browser has.",
            ));
        }
        Ok(content)
    }
}

fn cannot_apply(e: ApplyError) -> ApiError {
    match e {
        ApplyError::Unencodable { ch, .. } => ApiError::new(
            StatusCode::BAD_REQUEST,
            "UNENCODABLE",
            "This file's encoding cannot hold a character.",
        )
        .with_detail(ch),
        ApplyError::BadChanges => ApiError::bad_request("The changes do not fit the file."),
        ApplyError::BadEncoding => ApiError::bad_request("This encoding cannot be written."),
    }
}

fn changed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "CHANGED",
        "The file is not as it was when it was read.",
    )
}

/// `PUT /api/files/edit`, sent as an upload is, with the JSON of a [`SaveRequest`]:
/// `200 {"hash", "size", "mtime"}` of the file as it is now.
pub(crate) async fn save(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match run(&state, auth.as_deref(), &headers, body).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run(
    state: &Arc<AppState>,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Value, ApiError> {
    allow_browser(auth, headers)?;
    check_upload_headers(headers)?;
    let data = idle_limited(
        body.into_data_stream(),
        state.config.hooks.upload_idle(),
        None,
    );
    let body = read_text(Box::pin(data), MAX_EDITED as usize).await?;
    // A task of its own: when the browser goes away this handler is dropped, while the writing
    // goes on, and the next save of the file must still wait for it.
    let state_there = state.clone();
    tokio::spawn(async move { save_in_turn(&state_there, body).await })
        .await
        .map_err(|e| state.internal(SAVING, e))?
}

const SAVING: &str = "save a file";

async fn save_in_turn(state: &AppState, body: axum::body::Bytes) -> Result<Value, ApiError> {
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal(SAVING, hub_platform::NO_HOME_MESSAGE));
    };
    let protected = protected(state).await?;
    let (request, target, protected) = blocking(state, move || {
        let request = SaveRequest::parse(&body)?;
        let target = Target::of(&normalize_path(&request.path, &home)?)?;
        if let Some(lock) = protected.inside_lock_kind(&target.path) {
            return Err(path_locked(lock));
        }
        Ok((request, target, protected))
    })
    .await?;
    let _turn = state
        .files
        .edits
        .turn(hub_platform::dir_key(&target.path))
        .await;
    let (log, data_dir) = (state.log.clone(), state.config.data_dir.clone());
    blocking(state, move || {
        let saved = match (&request.base, target.exists) {
            (Some(base), true) => replace(&request, base, &target.path, &data_dir, &log),
            (None, false) => make(&request, &target.path, &protected, &log),
            (Some(_), false) => Err(ItemError::gone().into_api()),
            (None, true) => Err(changed()),
        }?;
        remove_leftovers(&target.path);
        Ok(saved)
    })
    .await
}

async fn blocking<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| state.internal(SAVING, e))?
}

fn io_error(e: &io::Error) -> ApiError {
    ItemError::from_io(e).into_api()
}

/// Where a path leads once every link in it is followed.
struct Target {
    path: PathBuf,
    exists: bool,
}

impl Target {
    /// A link whose file is gone leads to where that file was, so it can be made again.
    fn of(path: &Path) -> Result<Target, ApiError> {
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

fn saved(path: &Path, content: &[u8]) -> Result<Value, ApiError> {
    let meta = fs::metadata(path).map_err(|e| io_error(&e))?;
    Ok(json!({
        "hash": hash(content),
        "size": content.len(),
        "mtime": millis(meta.modified()),
    }))
}

/// Deletes what stopped saves of the file at `target` left beside it. What cannot be deleted stays:
/// this save is done either way.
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
    request: &SaveRequest,
    base: &str,
    target: &Path,
    data_dir: &Path,
    log: &Log,
) -> Result<Value, ApiError> {
    // Looked at before it is opened: opening a FIFO waits for a writer.
    if !fs::metadata(target).map_err(|e| io_error(&e))?.is_file() {
        return Err(FileError::NotAFile.into_api());
    }
    let mut file = File::open(target).map_err(|e| io_error(&e))?;
    let read_as = file.metadata().map_err(|e| io_error(&e))?;
    let old = read_at_most(&mut file, MAX_EDITED)
        .map_err(|e| io_error(&e))?
        .ok_or_else(too_big)?;
    drop(file);
    if hash(&old) != base {
        return Err(changed());
    }
    let content = request.new_content(Some(&old), log)?;

    let temp = part_beside(target)?;
    // Not a `PartFile` for as long as it is in use: for a moment it is the old content.
    let aside = part_beside(target)?.path().to_path_buf();
    let copy = copy_name(target);
    let (copy, far_copy) = (
        target.with_file_name(&copy),
        data_dir.join(FAR_COPIES).join(&copy),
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
        log.error(&format!(
            "save {}: failed half way; the old content is in {}",
            request.path,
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
    request: &SaveRequest,
    target: &Path,
    protected: &Protected,
    log: &Log,
) -> Result<Value, ApiError> {
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(FileError::NotAFile.into_api());
    };
    names::check(hub_platform::host_os(), &name.to_string_lossy())
        .map_err(|_| ApiError::bad_request("A file cannot have this name here."))?;
    let content = request.new_content(None, log)?;
    fs::create_dir_all(folder).map_err(|e| match ItemError::from_io(&e) {
        // Windows says so of a folder that would be inside a file.
        gone if gone.code == ItemCode::ItemGone => {
            ItemError::new(ItemCode::Failed, e.to_string()).into_api()
        }
        other => other.into_api(),
    })?;
    // Again, now that the folder is there: a link may have been put in the way meanwhile.
    if let Some(lock) = protected.inside_lock_kind(target) {
        return Err(path_locked(lock));
    }
    let temp = part_beside(target)?;
    // Made as any new file is, so it gets the permissions one gets here.
    let written = File::create_new(temp.path()).and_then(|mut file| {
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

/// Lets one save at a time at each file, by its resolved path.
#[derive(Default)]
pub(crate) struct Turns {
    files: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub(super) struct Turn {
    turns: Arc<Turns>,
    key: String,
    /// `None` only while it is dropped.
    held: Option<OwnedMutexGuard<()>>,
}

impl Turns {
    pub(super) async fn turn(self: &Arc<Self>, key: String) -> Turn {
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
