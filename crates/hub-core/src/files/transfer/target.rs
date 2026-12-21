//! The target side of a transfer (PRD-39 C1b), on the machine the files arrive at: the check of
//! names and conflicts (I4), and each file's part, written from where it stopped (I5). The
//! routes and the transfer engine on this machine use the same functions.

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
use crate::files::manage::protect::{path_locked, protected};
use crate::files::upload::{check_upload_headers, idle_limited, rel_ok, target};
use crate::log::Log;
use crate::server::{AppState, Db};

/// The most items one check (I4) may hold; the engine sends more in several.
const MAX_CHECK_ITEMS: usize = 5000;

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
