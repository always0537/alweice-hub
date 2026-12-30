use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures_util::{Stream, StreamExt};
use hub_base::Db;
use hub_base::auth::Auth;
use hub_base::clock::Clock;
use hub_base::error::ApiError;
use hub_base::log::Log;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::OwnedMutexGuard;
use tokio_util::sync::CancellationToken;

use super::TransferKind;
use crate::FilesState;
use crate::list::ListError;
use crate::manage::conflicts::{self, Conflict};
use crate::manage::errors::{ItemCode, ItemError};
use crate::manage::names;
use crate::manage::place::{OnExists, PartFile, place_part};
use crate::manage::protect::{path_locked, protected};
use crate::trash::{Reason, remove_item};
use crate::upload::{check_upload_headers, idle_limited, keep_folder_beside, rel_ok, target};

const MAX_CHECK_ITEMS: usize = 5000;
const MAX_DISCARD_PARTS: usize = 1000;
const SMALL_MAX: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileId(String);

impl FileId {
    pub fn parse(raw: &str) -> Option<FileId> {
        let (transfer, number) = raw.split_once('-')?;
        ulid::Ulid::from_string(transfer).ok()?;
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        number.parse::<u64>().ok()?;
        Some(FileId(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    pub rel: String,
    pub kind: TransferKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub items: Vec<CheckedItem>,
    pub conflicts: Vec<Conflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckedItem {
    pub rel: String,
    pub target: String,
    pub renamed: bool,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()).into_api())?
}

pub async fn check(
    state: &FilesState,
    dest: &Path,
    items: &[Incoming],
) -> Result<Checked, ApiError> {
    if let Some(bad) = items.iter().find(|item| !rel_ok(&item.rel)) {
        return Err(ApiError::bad_request(format!(
            "Not a path under the folder: {}",
            bad.rel
        )));
    }
    let protected = protected(state).await?;
    let (dest, items) = (dest.to_path_buf(), items.to_vec());
    blocking(move || {
        match fs::metadata(&dest) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(ListError::NotADir.into_api()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(ListError::NotFound.into_api());
            }
            Err(e) => return Err(ItemError::from_io(&e).into_api()),
        }
        if let Some(lock) = protected.inside_lock_kind(&dest) {
            return Err(path_locked(lock));
        }
        let os = hub_platform::host_os();
        let incoming: Vec<conflicts::Incoming> = items
            .iter()
            .map(|item| conflicts::Incoming {
                rel: target(os, &item.rel),
                is_dir: item.kind == TransferKind::Dir,
            })
            .collect();
        let checked = items
            .iter()
            .zip(&incoming)
            .map(|(item, to)| CheckedItem {
                rel: item.rel.clone(),
                target: to.rel.clone(),
                renamed: to.rel != item.rel,
            })
            .collect();
        Ok(Checked {
            items: checked,
            conflicts: conflicts::find(&dest, &incoming),
        })
    })
    .await
}

fn parse_check(body: &Map<String, Value>) -> Result<(String, Vec<Incoming>), ApiError> {
    let dest = hub_base::body::string_field(body, "dest")?.to_string();
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request("\"items\" must be a list."))?;
    if items.len() > MAX_CHECK_ITEMS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_CHECK_ITEMS} items can be checked at a time."
        )));
    }
    let bad = || {
        ApiError::bad_request(
            "Each item needs a path inside the folder and a kind (file, dir or link).",
        )
    };
    let items = items
        .iter()
        .map(|v| {
            let rel = v
                .get("rel")
                .and_then(Value::as_str)
                .filter(|rel| rel_ok(rel))
                .ok_or_else(bad)?;
            let kind = v
                .get("kind")
                .cloned()
                .and_then(|k| serde_json::from_value::<TransferKind>(k).ok())
                .ok_or_else(bad)?;
            Ok(Incoming {
                rel: rel.to_string(),
                kind,
            })
        })
        .collect::<Result<_, ApiError>>()?;
    Ok((dest, items))
}

fn absolute(state: &FilesState, raw: &str) -> Result<PathBuf, ApiError> {
    let Some(home) = state.config.home.as_deref() else {
        return Err(state.internal("take a transfer", hub_platform::NO_HOME_MESSAGE));
    };
    crate::normalize_path(raw, home)
        .map_err(|_| ApiError::bad_request(format!("Not an absolute path: {raw}")))
}

pub(crate) async fn post_check(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let checked = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers)?;
        let body = hub_base::body::object(body)?;
        let (dest, items) = parse_check(&body)?;
        let dest = absolute(&state, &dest)?;
        check(&state, &dest, &items).await
    };
    match checked.await {
        Ok(checked) => Json(checked).into_response(),
        Err(e) => e.into_response(),
    }
}

fn part_path(id: &FileId, dest: &Path) -> Option<PathBuf> {
    let (parent, name) = (dest.parent()?, dest.file_name()?);
    let mut part = OsString::from(".");
    part.push(name);
    part.push(".alweice-part-");
    part.push(id.as_str());
    Some(parent.join(part))
}

async fn checked_part(state: &FilesState, id: &FileId, dest: &Path) -> Result<PathBuf, ApiError> {
    let not_a_name = || ApiError::bad_request("The path must be absolute and end with a name.");
    if !dest.is_absolute() {
        return Err(not_a_name());
    }
    let (Some(parent), Some(name), Some(part)) =
        (dest.parent(), dest.file_name(), part_path(id, dest))
    else {
        return Err(not_a_name());
    };
    let name = name.to_string_lossy();
    names::check(hub_platform::host_os(), &name).map_err(|e| e.into_api(&name))?;
    let protected = protected(state).await?;
    let parent = parent.to_path_buf();
    blocking(move || match protected.inside_lock_kind(&parent) {
        Some(lock) => Err(path_locked(lock)),
        None => Ok(()),
    })
    .await?;
    Ok(part)
}

#[derive(Clone)]
struct Hashed {
    len: u64,
    sha: Sha256,
}

struct Slot {
    work: Arc<tokio::sync::Mutex<Option<Hashed>>>,
    turn: Mutex<CancellationToken>,
}

#[derive(Default)]
pub(crate) struct Parts {
    by_id: Mutex<HashMap<FileId, Arc<Slot>>>,
}

struct Turn {
    hashed: OwnedMutexGuard<Option<Hashed>>,
    cancel: CancellationToken,
}

#[derive(Debug)]
enum WriteError {
    Offset(u64),
    Api(ApiError),
}

impl Parts {
    async fn take(&self, id: &FileId) -> Turn {
        let slot = self
            .by_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(id.clone())
            .or_insert_with(|| {
                Arc::new(Slot {
                    work: Arc::default(),
                    turn: Mutex::new(CancellationToken::new()),
                })
            })
            .clone();
        let cancel = CancellationToken::new();
        let before = std::mem::replace(
            &mut *slot.turn.lock().unwrap_or_else(|p| p.into_inner()),
            cancel.clone(),
        );
        before.cancel();
        let hashed = slot.work.clone().lock_owned().await;
        Turn { hashed, cancel }
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn kept(&self) -> usize {
        self.by_id.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    fn forget(&self, id: &FileId) {
        let mut by_id = self.by_id.lock().unwrap_or_else(|p| p.into_inner());
        if by_id
            .get(id)
            .is_some_and(|slot| Arc::strong_count(slot) == 1)
        {
            by_id.remove(id);
        }
    }

    async fn length(&self, id: &FileId, part: &Path) -> Result<u64, ApiError> {
        let _turn = self.take(id).await;
        part_len(part)
            .await
            .map_err(|e| ItemError::from_io(&e).into_api())
    }

    async fn write(
        &self,
        id: &FileId,
        part: &Path,
        offset: u64,
        mut body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
    ) -> Result<u64, WriteError> {
        let mut turn = self.take(id).await;
        let api = |e: io::Error| WriteError::Api(ItemError::from_io(&e).into_api());
        let mut file = tokio::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(part)
            .await
            .map_err(api)?;
        let len = file.metadata().await.map_err(api)?.len();
        if len != offset {
            return Err(WriteError::Offset(len));
        }
        let mut hashed = match &*turn.hashed {
            Some(h) if h.len == offset => h.clone(),
            _ => hash_first(part, offset).await.map_err(api)?,
        };
        let mut failed = None;
        while !turn.cancel.is_cancelled() {
            let chunk = tokio::select! {
                biased;
                _ = turn.cancel.cancelled() => break,
                chunk = body.next() => chunk,
            };
            let Some(Ok(chunk)) = chunk else { break };
            // tokio hands the write to another thread: only after a flush is it in the file.
            let written = match file.write_all(&chunk).await {
                Ok(()) => file.flush().await,
                Err(e) => Err(e),
            };
            if let Err(e) = written {
                failed = Some(e);
                break;
            }
            hashed.sha.update(&chunk);
            hashed.len += chunk.len() as u64;
        }
        drop(file.into_std().await);
        *turn.hashed = Some(hashed.clone());
        match failed {
            Some(e) => Err(api(e)),
            None => Ok(hashed.len),
        }
    }
}

async fn part_len(part: &Path) -> io::Result<u64> {
    match tokio::fs::symlink_metadata(part).await {
        Ok(meta) => Ok(meta.len()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}

async fn hash_first(path: &Path, len: u64) -> io::Result<Hashed> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut sha = Sha256::new();
        let mut file = fs::File::open(&path)?.take(len);
        let mut buf = vec![0u8; 64 * 1024];
        let mut read = 0u64;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
            read += n as u64;
        }
        Ok(Hashed { len: read, sha })
    })
    .await
    .map_err(io::Error::other)?
}

pub async fn part_length(state: &FilesState, id: &FileId, dest: &Path) -> Result<u64, ApiError> {
    let part = checked_part(state, id, dest).await?;
    state.files.transfer_parts.length(id, &part).await
}

pub async fn write_part(
    state: &FilesState,
    id: &FileId,
    dest: &Path,
    offset: u64,
    body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) -> Result<u64, ApiError> {
    write_part_at(state, id, dest, offset, body)
        .await
        .map_err(|e| match e {
            WriteError::Offset(len) => offset_mismatch(len),
            WriteError::Api(e) => e,
        })
}

async fn write_part_at(
    state: &FilesState,
    id: &FileId,
    dest: &Path,
    offset: u64,
    body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) -> Result<u64, WriteError> {
    let part = checked_part(state, id, dest)
        .await
        .map_err(WriteError::Api)?;
    if let Some(folder) = part.parent().map(Path::to_path_buf) {
        blocking(move || {
            fs::create_dir_all(&folder).map_err(|_| {
                ItemError::new(ItemCode::PermissionDenied, "permission denied").into_api()
            })
        })
        .await
        .map_err(WriteError::Api)?;
    }
    state
        .files
        .transfer_parts
        .write(id, &part, offset, body)
        .await
}

fn offset_mismatch(len: u64) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "OFFSET_MISMATCH",
        format!("The part is {len} bytes long."),
    )
}

fn id_and_dest(
    state: &FilesState,
    query: &HashMap<String, String>,
) -> Result<(FileId, PathBuf), ApiError> {
    let id = query
        .get("id")
        .and_then(|raw| FileId::parse(raw))
        .ok_or_else(|| ApiError::bad_request("\"id\" must be <transfer id>-<number>."))?;
    let dest = query
        .get("dest")
        .ok_or_else(|| ApiError::bad_request("\"dest\" is needed."))?;
    Ok((id, absolute(state, dest)?))
}

pub(crate) async fn get_part(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
) -> Response {
    let length = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers)?;
        let Ok(Query(query)) = query else {
            return Err(ApiError::bad_request("Bad query."));
        };
        let (id, dest) = id_and_dest(&state, &query)?;
        part_length(&state, &id, &dest).await
    };
    match length.await {
        Ok(length) => Json(json!({ "length": length })).into_response(),
        Err(e) => e.into_response(),
    }
}

pub(crate) async fn put_part(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
    body: Body,
) -> Response {
    let written = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers).map_err(WriteError::Api)?;
        check_upload_headers(&headers).map_err(WriteError::Api)?;
        let Ok(Query(query)) = query else {
            return Err(WriteError::Api(ApiError::bad_request("Bad query.")));
        };
        let (id, dest) = id_and_dest(&state, &query).map_err(WriteError::Api)?;
        let Some(offset) = query.get("offset") else {
            return Err(WriteError::Api(ApiError::bad_request(
                "\"offset\" is needed.",
            )));
        };
        let offset = crate::count_param(Some(offset), 0).map_err(WriteError::Api)?;
        let data = idle_limited(
            body.into_data_stream(),
            state.base_hooks.upload_idle(),
            None,
        );
        write_part_at(&state, &id, &dest, offset, Box::pin(data)).await
    };
    match written.await {
        Ok(length) => Json(json!({ "length": length })).into_response(),
        Err(WriteError::Offset(length)) => {
            let e = offset_mismatch(length);
            let body = json!({
                "error": {"code": e.code, "message": e.message},
                "length": length,
            });
            (e.status, Json(body)).into_response()
        }
        Err(WriteError::Api(e)) => e.into_response(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnConflict {
    Replace,
    Keep,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub id: FileId,
    pub dest: PathBuf,
    pub kind: TransferKind,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
    pub target: Option<String>,
    pub conflict: OnConflict,
}

fn part_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "PART_MISMATCH",
        "The part of this file is missing or not its size.",
    )
}

fn hash_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "HASH_MISMATCH",
        "What arrived does not match the file that was sent.",
    )
}

async fn placed(state: &FilesState, id: &FileId) -> Result<Option<PathBuf>, ApiError> {
    let id = id.as_str().to_string();
    state
        .db
        .call(move |c| {
            c.query_row(
                "SELECT path FROM transfer_placed WHERE id = ?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .map(|p| Some(PathBuf::from(p)))
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        })
        .await
        .map_err(|e| state.internal("read the placed transfer files", e))
}

async fn record_placed(state: &FilesState, id: &FileId, path: &Path, sha256: &str) {
    let (id, path, sha256) = (
        id.as_str().to_string(),
        path.to_string_lossy().into_owned(),
        sha256.to_string(),
    );
    let at = state.config.clock.now().saturating_mul(1000);
    let written = state
        .db
        .call(move |c| {
            c.execute(
                "INSERT OR REPLACE INTO transfer_placed (id, path, sha256, at)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, path, sha256, at],
            )
        })
        .await;
    if let Err(e) = written {
        state
            .log
            .error(&format!("Could not note a placed transfer file: {e}"));
    }
}

fn on_exists(state: &FilesState, conflict: OnConflict) -> OnExists<'_> {
    match conflict {
        OnConflict::Replace => OnExists::ReplaceVia(&*state.files.trash),
        OnConflict::Keep => OnExists::KeepBoth,
        OnConflict::Fail => OnExists::Fail,
    }
}

pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn finish(state: &FilesState, f: &Finish) -> Result<PathBuf, ApiError> {
    let part = checked_part(state, &f.id, &f.dest).await?;
    let file = match f.kind {
        TransferKind::File => Some(file_parts(f)?),
        TransferKind::Link if f.target.as_deref().is_none_or(str::is_empty) => {
            return Err(ApiError::bad_request("A link needs its \"target\"."));
        }
        _ => None,
    };
    let parts = &state.files.transfer_parts;
    let mut turn = parts.take(&f.id).await;
    let done = match (placed(state, &f.id).await, f.kind, file) {
        (Err(e), ..) => Err(e),
        (Ok(Some(path)), TransferKind::Dir, _) => refresh_kept_dir(path, f).await,
        (Ok(Some(path)), ..) => Ok(path),
        (Ok(None), TransferKind::File, Some((size, sha256, mtime))) => {
            finish_file(state, f, &part, &mut turn, size, &sha256, mtime).await
        }
        (Ok(None), TransferKind::Dir, _) => finish_dir(state, f).await,
        (Ok(None), ..) => finish_link(state, f, &part).await,
    };
    drop(turn);
    if done.is_ok() {
        parts.forget(&f.id);
    }
    done
}

async fn finish_file(
    state: &FilesState,
    f: &Finish,
    part: &Path,
    turn: &mut Turn,
    size: u64,
    sha256: &str,
    mtime: i64,
) -> Result<PathBuf, ApiError> {
    match tokio::fs::symlink_metadata(part).await {
        Ok(meta) if meta.is_file() && meta.len() == size => {}
        Ok(_) => return Err(part_mismatch()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(part_mismatch()),
        Err(e) => return Err(ItemError::from_io(&e).into_api()),
    }
    let hashed = match &*turn.hashed {
        Some(h) if h.len == size => h.clone(),
        _ => hash_first(part, size)
            .await
            .map_err(|e| ItemError::from_io(&e).into_api())?,
    };
    if hex(&hashed.sha.finalize()) != sha256 {
        *turn.hashed = None;
        let _ = tokio::fs::remove_file(part).await;
        return Err(hash_mismatch());
    }
    set_times(part, Some(mtime), f.mode).await?;
    let path = place_part(part, &f.dest, on_exists(state, f.conflict))
        .await
        .map_err(ItemError::into_api)?;
    record_placed(state, &f.id, &path, sha256).await;
    Ok(path)
}

async fn refresh_kept_dir(path: PathBuf, f: &Finish) -> Result<PathBuf, ApiError> {
    let at = path.clone();
    let is_dir = blocking(move || Ok(fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()))).await?;
    if is_dir {
        set_times(&path, f.mtime, f.mode).await?;
    }
    Ok(path)
}

async fn set_times(path: &Path, mtime: Option<i64>, mode: Option<u32>) -> Result<(), ApiError> {
    let path = path.to_path_buf();
    blocking(move || {
        let set = || -> io::Result<()> {
            if let Some(ms) = mtime {
                hub_platform::set_modified(&path, ms)?;
            }
            if let Some(mode) = mode {
                hub_platform::set_unix_mode(&path, mode)?;
            }
            Ok(())
        };
        set().map_err(|e| ItemError::from_io(&e).into_api())
    })
    .await
}

async fn finish_dir(state: &FilesState, f: &Finish) -> Result<PathBuf, ApiError> {
    let dest = f.dest.clone();
    let at = dest.clone();
    let protected = protected(state).await?;
    let blocker = blocking(move || {
        if fs::metadata(&at).is_ok_and(|m| m.is_dir()) {
            if let Some(lock) = protected.inside_lock_kind(&at) {
                return Err(path_locked(lock));
            }
            return Ok(false);
        }
        match fs::symlink_metadata(&at) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(ItemError::from_io(&e).into_api()),
        }
    })
    .await?;
    let mut path = dest.clone();
    let mut kept = false;
    if blocker {
        match f.conflict {
            OnConflict::Fail => return Err(ItemError::skipped_new_conflict().into_api()),
            OnConflict::Replace => match state.files.trash.put(&dest, Reason::Replaced).await {
                Ok(_)
                | Err(ItemError {
                    code: ItemCode::ItemGone,
                    ..
                }) => {}
                Err(e) => return Err(e.into_api()),
            },
            OnConflict::Keep => {
                let from = dest.clone();
                path = blocking(move || keep_folder_beside(&from)).await?;
                kept = true;
            }
        }
    }
    let made = path.clone();
    blocking(move || fs::create_dir_all(&made).map_err(|e| ItemError::from_io(&e).into_api()))
        .await?;
    set_times(&path, f.mtime, f.mode).await?;
    if kept {
        record_placed(state, &f.id, &path, "").await;
    }
    Ok(path)
}

async fn finish_link(state: &FilesState, f: &Finish, part: &Path) -> Result<PathBuf, ApiError> {
    let target = f.target.clone().unwrap_or_default();
    let (at, to) = (part.to_path_buf(), target.clone());
    blocking(move || {
        if fs::symlink_metadata(&at).is_ok_and(|m| !m.is_dir()) {
            remove_item(&at).map_err(|e| ItemError::from_io(&e).into_api())?;
        }
        hub_platform::make_link(&to, &at).map_err(|e| match e.kind() {
            io::ErrorKind::Unsupported => ItemError::link_unsupported(&to).into_api(),
            _ => ItemError::from_io(&e).into_api(),
        })
    })
    .await?;
    match place_part(part, &f.dest, on_exists(state, f.conflict)).await {
        Ok(path) => {
            record_placed(state, &f.id, &path, "").await;
            Ok(path)
        }
        Err(e) => {
            let at = part.to_path_buf();
            let _ = tokio::task::spawn_blocking(move || remove_item(&at)).await;
            Err(e.into_api())
        }
    }
}

fn parse_finish(state: &FilesState, body: &Map<String, Value>) -> Result<Finish, ApiError> {
    let id = FileId::parse(hub_base::body::string_field(body, "id")?)
        .ok_or_else(|| ApiError::bad_request("\"id\" must be <transfer id>-<number>."))?;
    let dest = absolute(state, hub_base::body::string_field(body, "dest")?)?;
    let kind = body
        .get("kind")
        .cloned()
        .and_then(|k| serde_json::from_value::<TransferKind>(k).ok())
        .ok_or_else(|| ApiError::bad_request("\"kind\" must be file, dir or link."))?;
    let conflict = parse_conflict(body.get("conflict").and_then(Value::as_str))?;
    let optional = |key: &str| match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(v)),
    };
    let wrong = |key: &str| ApiError::bad_request(format!("\"{key}\" has the wrong type."));
    let size = match optional("size")? {
        None => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| wrong("size"))?),
    };
    let sha256 = match optional("sha256")? {
        None => None,
        Some(v) => Some(v.as_str().ok_or_else(|| wrong("sha256"))?.to_string()),
    };
    let mtime = match optional("mtime")? {
        None => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| wrong("mtime"))?),
    };
    let mode = match optional("mode")? {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|m| u32::try_from(m).ok())
                .ok_or_else(|| wrong("mode"))?,
        ),
    };
    let target = match optional("target")? {
        None => None,
        Some(v) => Some(v.as_str().ok_or_else(|| wrong("target"))?.to_string()),
    };
    Ok(Finish {
        id,
        dest,
        kind,
        size,
        sha256,
        mtime,
        mode,
        target,
        conflict,
    })
}

fn parse_conflict(raw: Option<&str>) -> Result<OnConflict, ApiError> {
    match raw {
        Some("replace") => Ok(OnConflict::Replace),
        Some("keep") => Ok(OnConflict::Keep),
        Some("fail") => Ok(OnConflict::Fail),
        _ => Err(ApiError::bad_request(
            "\"conflict\" must be replace, keep or fail.",
        )),
    }
}

pub(crate) async fn post_finish(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let done = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers)?;
        let body = hub_base::body::object(body)?;
        let f = parse_finish(&state, &body)?;
        finish(&state, &f).await
    };
    match done.await {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(e) => e.into_response(),
    }
}

fn file_parts(f: &Finish) -> Result<(u64, String, i64), ApiError> {
    let (Some(size), Some(sha256), Some(mtime)) = (f.size, f.sha256.as_deref(), f.mtime) else {
        return Err(ApiError::bad_request(
            "A file needs \"size\", \"sha256\" and \"mtime\".",
        ));
    };
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request("\"sha256\" must be 64 hex digits."));
    }
    Ok((size, sha256.to_ascii_lowercase(), mtime))
}

pub async fn put_small(
    state: &FilesState,
    f: &Finish,
    body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) -> Result<PathBuf, ApiError> {
    if f.kind != TransferKind::File {
        return Err(ApiError::bad_request("Only a file is sent in one request."));
    }
    let (size, sha256, mtime) = file_parts(f)?;
    if size > SMALL_MAX {
        return Err(ApiError::bad_request(format!(
            "A file sent in one request is at most {SMALL_MAX} bytes."
        )));
    }
    checked_part(state, &f.id, &f.dest).await?;
    let parts = &state.files.transfer_parts;
    let turn = parts.take(&f.id).await;
    let done = match placed(state, &f.id).await {
        Ok(Some(path)) => Ok(path),
        Ok(None) => write_small(state, f, size, &sha256, mtime, body).await,
        Err(e) => Err(e),
    };
    drop(turn);
    if done.is_ok() {
        parts.forget(&f.id);
    }
    done
}

async fn write_small(
    state: &FilesState,
    f: &Finish,
    size: u64,
    sha256: &str,
    mtime: i64,
    body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) -> Result<PathBuf, ApiError> {
    let Some(part) = PartFile::beside(&f.dest) else {
        return Err(ApiError::bad_request("The path must end with a name."));
    };
    if let Some(folder) = part.path().parent().map(Path::to_path_buf) {
        blocking(move || {
            fs::create_dir_all(&folder).map_err(|_| {
                ItemError::new(ItemCode::PermissionDenied, "permission denied").into_api()
            })
        })
        .await?;
    }
    let digest = write_whole(part.path(), size, body).await?;
    if digest.as_deref() != Some(sha256) {
        return Err(hash_mismatch());
    }
    set_times(part.path(), Some(mtime), f.mode).await?;
    let path = place_part(part.path(), &f.dest, on_exists(state, f.conflict))
        .await
        .map_err(ItemError::into_api)?;
    part.keep();
    record_placed(state, &f.id, &path, sha256).await;
    Ok(path)
}

async fn write_whole(
    part: &Path,
    size: u64,
    mut body: impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) -> Result<Option<String>, ApiError> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part)
        .await
        .map_err(|e| ItemError::from_io(&e).into_api())?;
    let mut sha = Sha256::new();
    let mut len = 0u64;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "FAILED",
                "The file stopped coming.",
            )
        })?;
        len += chunk.len() as u64;
        if len > size {
            return Ok(None);
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| ItemError::from_io(&e).into_api())?;
        sha.update(&chunk);
    }
    file.flush()
        .await
        .map_err(|e| ItemError::from_io(&e).into_api())?;
    // Closed before the rename: Windows will not rename a file that is still open.
    drop(file.into_std().await);
    Ok((len == size).then(|| hex(&sha.finalize())))
}

pub(crate) async fn put_file(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
    body: Body,
) -> Response {
    let done = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers)?;
        check_upload_headers(&headers)?;
        let Ok(Query(query)) = query else {
            return Err(ApiError::bad_request("Bad query."));
        };
        let (id, dest) = id_and_dest(&state, &query)?;
        let number = |key: &str| -> Result<Option<i64>, ApiError> {
            query
                .get(key)
                .map(|raw| {
                    raw.parse::<i64>()
                        .map_err(|_| ApiError::bad_request(format!("Not a number: {raw}")))
                })
                .transpose()
        };
        let Some(size) = query.get("size") else {
            return Err(ApiError::bad_request("\"size\" is needed."));
        };
        let size = crate::count_param(Some(size), 0)?;
        let mode = match number("mode")? {
            None => None,
            Some(m) => Some(
                u32::try_from(m).map_err(|_| ApiError::bad_request(format!("Not a mode: {m}")))?,
            ),
        };
        let f = Finish {
            id,
            dest,
            kind: TransferKind::File,
            size: Some(size),
            sha256: query.get("sha256").cloned(),
            mtime: number("mtime")?,
            mode,
            target: None,
            conflict: parse_conflict(query.get("conflict").map(String::as_str))?,
        };
        let data = idle_limited(
            body.into_data_stream(),
            state.base_hooks.upload_idle(),
            None,
        );
        put_small(&state, &f, Box::pin(data)).await
    };
    match done.await {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub id: FileId,
    pub dest: PathBuf,
}

pub async fn discard(state: &FilesState, parts: &[Part]) -> Result<(), ApiError> {
    let mut paths = Vec::with_capacity(parts.len());
    for p in parts {
        match part_path(&p.id, &p.dest) {
            Some(path) if p.dest.is_absolute() => paths.push(path),
            _ => {
                return Err(ApiError::bad_request(format!(
                    "Not a file's path: {}",
                    p.dest.display()
                )));
            }
        }
    }
    let protected = protected(state).await?;
    let table = &state.files.transfer_parts;
    for (p, path) in parts.iter().zip(paths) {
        let turn = table.take(&p.id).await;
        let protected = protected.clone();
        let removed = blocking(move || {
            if path.parent().is_some_and(|dir| protected.inside_lock(dir)) {
                return Ok(());
            }
            match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    Err(ItemError::from_io(&e).into_api())
                }
                _ => Ok(()),
            }
        })
        .await;
        drop(turn);
        table.forget(&p.id);
        removed?;
    }
    let ids: Vec<String> = parts.iter().map(|p| p.id.as_str().to_string()).collect();
    state
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            for id in &ids {
                tx.execute("DELETE FROM transfer_placed WHERE id = ?1", [id])?;
            }
            tx.commit()
        })
        .await
        .map_err(|e| state.internal("forget placed transfer files", e))
}

fn parse_discard(state: &FilesState, body: &Map<String, Value>) -> Result<Vec<Part>, ApiError> {
    let parts = body
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request("\"parts\" must be a list."))?;
    if parts.len() > MAX_DISCARD_PARTS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_DISCARD_PARTS} parts can be dropped at a time."
        )));
    }
    parts
        .iter()
        .map(|v| {
            let bad = || ApiError::bad_request("Each part needs its \"id\" and \"dest\".");
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .and_then(FileId::parse)
                .ok_or_else(bad)?;
            let dest = v.get("dest").and_then(Value::as_str).ok_or_else(bad)?;
            Ok(Part {
                id,
                dest: absolute(state, dest)?,
            })
        })
        .collect()
}

pub(crate) async fn post_discard(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let done = async {
        hub_base::auth::allow_browser(auth.as_deref(), &headers)?;
        let body = hub_base::body::object(body)?;
        let parts = parse_discard(&state, &body)?;
        discard(&state, &parts).await
    };
    match done.await {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => e.into_response(),
    }
}

const PLACED_KEPT_SECS: i64 = 8 * 24 * 3600;

const CLEANUP_EVERY: Duration = Duration::from_secs(6 * 3600);

pub(crate) async fn cleanup_placed(db: &Db, clock: &dyn Clock) -> Result<usize, String> {
    let before = (clock.now() - PLACED_KEPT_SECS).saturating_mul(1000);
    db.call(move |c| c.execute("DELETE FROM transfer_placed WHERE at < ?1", [before]))
        .await
        .map_err(|e| format!("Could not clear the old placed transfer files: {e}"))
}

pub(crate) async fn start_cleanup(db: Db, clock: Arc<dyn Clock>, log: Log) {
    if let Err(e) = cleanup_placed(&db, &*clock).await {
        log.error(&e);
    }
    let mut every =
        tokio::time::interval_at(tokio::time::Instant::now() + CLEANUP_EVERY, CLEANUP_EVERY);
    tokio::spawn(async move {
        loop {
            every.tick().await;
            if let Err(e) = cleanup_placed(&db, &*clock).await {
                log.error(&e);
            }
        }
    });
}

#[cfg(test)]
mod tests;
