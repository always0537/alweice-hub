//! The target side of a transfer (PRD-39 C1b), on the machine the files arrive at: the check of
//! names and conflicts (I4), each file's part, written from where it stopped (I5), and putting
//! a file whose hash is right, a folder or a link at its name (I6), a small file in one request
//! (I6b), and dropping parts (I7). The routes and the transfer engine on this machine use the
//! same functions.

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
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::OwnedMutexGuard;
use tokio_util::sync::CancellationToken;

use super::TransferKind;
use crate::auth::Auth;
use crate::clock::Clock;
use crate::error::ApiError;
use crate::files::list::ListError;
use crate::files::manage::conflicts::{self, Conflict};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::names;
use crate::files::manage::place::{OnExists, PartFile, place_part};
use crate::files::manage::protect::{path_locked, protected};
use crate::files::trash::{Reason, remove_item};
use crate::files::upload::{
    check_upload_headers, idle_limited, keep_folder_beside, rel_ok, target,
};
use crate::log::Log;
use crate::server::{AppState, Db};

/// The most items one check (I4) may hold; the engine sends more in several.
const MAX_CHECK_ITEMS: usize = 5000;
/// The most parts one discard (I7) may name.
const MAX_DISCARD_PARTS: usize = 1000;
/// The largest file sent in one request (ADR-39-5).
const SMALL_MAX: u64 = 8 * 1024 * 1024;

/// A file's id in a transfer: `<transfer ULID>-<file number>`. Its part file is named by it, so
/// nothing else is taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FileId(String);

impl FileId {
    pub(crate) fn parse(raw: &str) -> Option<FileId> {
        let (transfer, number) = raw.split_once('-')?;
        ulid::Ulid::from_string(transfer).ok()?;
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        number.parse::<u64>().ok()?;
        Some(FileId(raw.to_string()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// One item of a check, by its path under the destination (`/` between parts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Incoming {
    pub rel: String,
    pub kind: TransferKind,
}

/// What I4 answers: every item, in the order asked, and the conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Checked {
    pub items: Vec<CheckedItem>,
    pub conflicts: Vec<Conflict>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CheckedItem {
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

/// I4: the names `items` get in `dest` (decision 25) and what they meet there (PRD-38 I5). A
/// link counts as a file. Creates nothing.
pub(crate) async fn check(
    state: &AppState,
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

/// `{"dest", "items": [{"rel", "kind"}]}`, at most [`MAX_CHECK_ITEMS`] items.
fn parse_check(body: &Map<String, Value>) -> Result<(String, Vec<Incoming>), ApiError> {
    let dest = crate::body::string_field(body, "dest")?.to_string();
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

/// `raw` normalized; anything but an absolute path is `400 BAD_REQUEST`.
fn absolute(state: &AppState, raw: &str) -> Result<PathBuf, ApiError> {
    let Some(home) = state.config.home.as_deref() else {
        return Err(state.internal("take a transfer", hub_platform::NO_HOME_MESSAGE));
    };
    crate::files::normalize_path(raw, home)
        .map_err(|_| ApiError::bad_request(format!("Not an absolute path: {raw}")))
}

/// `POST /api/files/transfer/check {"dest", "items"}`: `{"items", "conflicts"}`.
pub(crate) async fn post_check(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let checked = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
        let body = crate::body::object(body)?;
        let (dest, items) = parse_check(&body)?;
        let dest = absolute(&state, &dest)?;
        check(&state, &dest, &items).await
    };
    match checked.await {
        Ok(checked) => Json(checked).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The part file of `id` for `dest`: `.<name>.alweice-part-<id>` beside it, named the same each
/// time so a transfer can go on with it.
fn part_path(id: &FileId, dest: &Path) -> Option<PathBuf> {
    let (parent, name) = (dest.parent()?, dest.file_name()?);
    let mut part = OsString::from(".");
    part.push(name);
    part.push(".alweice-part-");
    part.push(id.as_str());
    Some(parent.join(part))
}

/// The part file of `id` for `dest`, once `dest` is an absolute path whose name may be used
/// here and whose folder may take new items.
async fn checked_part(state: &AppState, id: &FileId, dest: &Path) -> Result<PathBuf, ApiError> {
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

/// The SHA-256 of a part's first `len` bytes, as the last writer left it.
#[derive(Clone)]
struct Hashed {
    len: u64,
    sha: Sha256,
}

/// One file id's part: whoever works on it holds `work`; `turn` is the token of the latest to
/// ask, so the one holding `work` knows to stop.
struct Slot {
    work: Arc<tokio::sync::Mutex<Option<Hashed>>>,
    turn: Mutex<CancellationToken>,
}

/// The parts being written, one worker at a time per file id, and the hash each writer left
/// (ADR-39-3: kept in memory, so a part written on after a restart is read again).
#[derive(Default)]
pub(crate) struct Parts {
    by_id: Mutex<HashMap<FileId, Arc<Slot>>>,
}

/// One request's hold on a file id's part: no one else works on it until this is dropped.
struct Turn {
    hashed: OwnedMutexGuard<Option<Hashed>>,
    /// Cancelled once a later request asks for the part.
    cancel: CancellationToken,
}

/// Why a write stopped before its body ended.
#[derive(Debug)]
enum WriteError {
    /// The offset is not where the part ends; it ends at this length.
    Offset(u64),
    Api(ApiError),
}

impl Parts {
    /// Waits for the part of `id`, first telling whoever holds it to stop: a writer whose
    /// connection was cut would otherwise hold it until its idle limit.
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

    /// Drops what is kept for `id` once it is placed or discarded, unless someone waits for it.
    fn forget(&self, id: &FileId) {
        let mut by_id = self.by_id.lock().unwrap_or_else(|p| p.into_inner());
        if by_id
            .get(id)
            .is_some_and(|slot| Arc::strong_count(slot) == 1)
        {
            by_id.remove(id);
        }
    }

    /// The length of the part at `part`; 0 when there is none.
    async fn length(&self, id: &FileId, part: &Path) -> Result<u64, ApiError> {
        let _turn = self.take(id).await;
        part_len(part)
            .await
            .map_err(|e| ItemError::from_io(&e).into_api())
    }

    /// Writes `body` on at the end of the part at `part`, which must be `offset` long, until
    /// the body ends, fails or a later request takes the part; what was written stays. The
    /// part's length after.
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
            // The body ending early, failing or going quiet all keep what was written.
            let Some(Ok(chunk)) = chunk else { break };
            // Flushed before it counts: tokio hands the write to another thread, and the length
            // and hash must only cover what is in the file.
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
        // Closed before the part is let go, so the next one finds it whole.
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

/// The hash of the first `len` bytes of the file at `path`, read again (a restart lost the
/// writer's, or it covers another length).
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

/// I5: how long the part of `id` for `dest` is (0 when there is none), once no writer holds it.
pub(crate) async fn part_length(
    state: &AppState,
    id: &FileId,
    dest: &Path,
) -> Result<u64, ApiError> {
    let part = checked_part(state, id, dest).await?;
    state.files.transfer_parts.length(id, &part).await
}

/// I5: writes `body` on at `offset` of the part of `id` for `dest`, making the folders above
/// it. The part's length after; what was written stays when the body stops early.
// For the transfer engine (PRD39-S4a); the route answers the offset's length itself.
#[allow(dead_code)]
pub(crate) async fn write_part(
    state: &AppState,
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
    state: &AppState,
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

/// `409 OFFSET_MISMATCH`: the part is `len` long, not as long as the offset said.
fn offset_mismatch(len: u64) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "OFFSET_MISMATCH",
        format!("The part is {len} bytes long."),
    )
}

/// The id and destination of a part from the query, or `400 BAD_REQUEST`.
fn id_and_dest(
    state: &AppState,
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

/// `GET /api/files/transfer/part?id=…&dest=…`: `{"length"}`.
pub(crate) async fn get_part(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
) -> Response {
    let length = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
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

/// `PUT /api/files/transfer/part?id=…&dest=…&offset=<n>`, the bytes from `offset` as the body:
/// `{"length"}`; `409 OFFSET_MISMATCH` with the part's `length` beside the error.
pub(crate) async fn put_part(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
    body: Body,
) -> Response {
    let written = async {
        crate::files::allow_files(auth.as_deref(), &headers).map_err(WriteError::Api)?;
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
        let offset = crate::files::count_param(Some(offset), 0).map_err(WriteError::Api)?;
        let data = idle_limited(
            body.into_data_stream(),
            state.config.hooks.upload_idle(),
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

/// What to do when the name is taken (decision 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnConflict {
    Replace,
    Keep,
    Fail,
}

/// I6: what to put at `dest` for the file id `id`. A file needs `size`, `sha256` and `mtime`; a
/// link needs `target`; `mode` is left out where the source has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finish {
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

/// `409 PART_MISMATCH`: the part is not there, or not as long as the file.
fn part_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "PART_MISMATCH",
        "The part of this file is missing or not its size.",
    )
}

/// `409 HASH_MISMATCH`: what arrived is not the file that was sent.
fn hash_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "HASH_MISMATCH",
        "What arrived does not match the file that was sent.",
    )
}

/// Where the file id was put already, if it was.
async fn placed(state: &AppState, id: &FileId) -> Result<Option<PathBuf>, ApiError> {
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

/// Notes that the file id is at `path` now, so a finish sent again answers the same. It is
/// there whether or not this is written: a failure is logged, not answered.
async fn record_placed(state: &AppState, id: &FileId, path: &Path, sha256: &str) {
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

fn on_exists(state: &AppState, conflict: OnConflict) -> OnExists<'_> {
    match conflict {
        OnConflict::Replace => OnExists::ReplaceVia(&*state.files.trash),
        OnConflict::Keep => OnExists::KeepBoth,
        OnConflict::Fail => OnExists::Fail,
    }
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// I6: puts the file, folder or link of `f.id` at `f.dest`, or where `f.conflict` says. Where
/// it went; the same place again, touching nothing, once the id was put somewhere.
pub(crate) async fn finish(state: &AppState, f: &Finish) -> Result<PathBuf, ApiError> {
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
    state: &AppState,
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
    // A failure leaves the part: the engine discards it (I7) or tries again.
    let path = place_part(part, &f.dest, on_exists(state, f.conflict))
        .await
        .map_err(ItemError::into_api)?;
    record_placed(state, &f.id, &path, sha256).await;
    Ok(path)
}

/// A folder finish for an id already placed: a folder kept beside a file. The engine sends it
/// again once the folder's contents are done (DESIGN detail 24), so its time and mode are set
/// on the folder made then; nothing new is made.
async fn refresh_kept_dir(path: PathBuf, f: &Finish) -> Result<PathBuf, ApiError> {
    let at = path.clone();
    let is_dir = blocking(move || Ok(fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()))).await?;
    if is_dir {
        set_times(&path, f.mtime, f.mode).await?;
    }
    Ok(path)
}

/// Sets the modification time (before a rename, which keeps it) and the Linux mode of `path`.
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

/// A folder: made, or merged with the folder already there; its time and mode set once all in
/// it is done. A file or link of its name is a conflict.
async fn finish_dir(state: &AppState, f: &Finish) -> Result<PathBuf, ApiError> {
    let dest = f.dest.clone();
    let at = dest.clone();
    let protected = protected(state).await?;
    let blocker = blocking(move || {
        if fs::metadata(&at).is_ok_and(|m| m.is_dir()) {
            // Merged into as it is, home and the folders above Hub's own included; only a
            // folder Hub keeps to itself (reached through a link too, which the time and mode
            // would follow) keeps its own.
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
                // Gone already: its name is free, as if it had been moved away.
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
    // Only a folder kept beside a file is noted: sent again, it would make another.
    if kept {
        record_placed(state, &f.id, &path, "").await;
    }
    Ok(path)
}

/// A link: made at the part's name, then put at its own like a file, so a half-made link never
/// has the real name.
async fn finish_link(state: &AppState, f: &Finish, part: &Path) -> Result<PathBuf, ApiError> {
    let target = f.target.clone().unwrap_or_default();
    let (at, to) = (part.to_path_buf(), target.clone());
    blocking(move || {
        // What an earlier try left at the part's name; a real folder there is not ours to
        // delete, and making the link then fails.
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

/// I6's body: `{"id", "dest", "kind", "size", "sha256", "mtime", "mode", "target", "conflict"}`.
fn parse_finish(state: &AppState, body: &Map<String, Value>) -> Result<Finish, ApiError> {
    let id = FileId::parse(crate::body::string_field(body, "id")?)
        .ok_or_else(|| ApiError::bad_request("\"id\" must be <transfer id>-<number>."))?;
    let dest = absolute(state, crate::body::string_field(body, "dest")?)?;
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

/// `POST /api/files/transfer/finish {...}`: `{"path"}`.
pub(crate) async fn post_finish(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let done = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
        let body = crate::body::object(body)?;
        let f = parse_finish(&state, &body)?;
        finish(&state, &f).await
    };
    match done.await {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The file parts of I6: its size, hash and modification time, once each is there and right.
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

/// I6b: writes `body`, the whole file of `f.id`, beside `f.dest` and puts it there as I6 does
/// once its size and hash are right. Nothing is left when it is not, or the body stops. Sent
/// again for an id already put somewhere, answers that place without reading the body.
pub(crate) async fn put_small(
    state: &AppState,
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
    state: &AppState,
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

/// Writes `body` to a new file at `part`, hashing it: its SHA-256 when it is `size` bytes long,
/// `None` when it is not. A body that stops is `400 FAILED`.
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

/// `PUT /api/files/transfer/file?id=…&dest=…&size=…&sha256=…&mtime=…[&mode=…]&conflict=…`, the
/// whole file as the body: `{"path"}`.
pub(crate) async fn put_file(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
    body: Body,
) -> Response {
    let done = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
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
        let size = crate::files::count_param(Some(size), 0)?;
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
            state.config.hooks.upload_idle(),
            None,
        );
        put_small(&state, &f, Box::pin(data)).await
    };
    match done.await {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// One part to drop (I7): the file id and where the file was to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub id: FileId,
    pub dest: PathBuf,
}

/// I7: stops the writer of each part, deletes the part and forgets where its file was put.
/// What is not there is skipped, and so is a part in a folder Hub keeps to itself.
pub(crate) async fn discard(state: &AppState, parts: &[Part]) -> Result<(), ApiError> {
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

/// `{"parts": [{"id", "dest"}]}`, at most [`MAX_DISCARD_PARTS`].
fn parse_discard(state: &AppState, body: &Map<String, Value>) -> Result<Vec<Part>, ApiError> {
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

/// `POST /api/files/transfer/discard {"parts"}`: `{}`.
pub(crate) async fn post_discard(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let done = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
        let body = crate::body::object(body)?;
        let parts = parse_discard(&state, &body)?;
        discard(&state, &parts).await
    };
    match done.await {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => e.into_response(),
    }
}

/// How long a `transfer_placed` row is kept: a transfer is kept at most 7 days (decision 18),
/// and a day more covers a finish sent again at its very end.
const PLACED_KEPT_SECS: i64 = 8 * 24 * 3600;

/// How often the cleanup of `transfer_placed` runs after the first time.
const CLEANUP_EVERY: Duration = Duration::from_secs(6 * 3600);

/// Deletes the `transfer_placed` rows over 8 days old by `clock`; how many went.
pub(crate) async fn cleanup_placed(db: &Db, clock: &dyn Clock) -> Result<usize, String> {
    let before = (clock.now() - PLACED_KEPT_SECS).saturating_mul(1000);
    db.call(move |c| c.execute("DELETE FROM transfer_placed WHERE at < ?1", [before]))
        .await
        .map_err(|e| format!("Could not clear the old placed transfer files: {e}"))
}

/// Runs [`cleanup_placed`] now, then every 6 hours, the first time 6 hours from now.
pub(crate) async fn start_cleanup(db: Db, clock: Arc<dyn Clock>, log: Log) {
    if let Err(e) = cleanup_placed(&db, &*clock).await {
        log.error(&e);
    }
    // Timed from the call, not from when the task first runs.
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
