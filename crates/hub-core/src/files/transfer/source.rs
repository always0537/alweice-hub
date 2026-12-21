//! The source side of a transfer (PRD-39 C1a), on the machine the files leave: the plan of
//! what to send (I1), a file read from an offset (I2) and its hash (I3). The routes and the
//! transfer engine on this machine use the same functions.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures_util::Stream;
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::mpsc;

use super::TransferKind;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::place::{EntryKind, walk_no_follow_with_paths};
use crate::server::AppState;

/// How many plan lines wait for the reader before the walk pauses.
const PLAN_QUEUE: usize = 256;
/// The most one read of a file takes at a time.
const CHUNK: usize = 64 * 1024;

const SIZE_HEADER: HeaderName = HeaderName::from_static("x-alweice-size");
const MTIME_HEADER: HeaderName = HeaderName::from_static("x-alweice-mtime");

/// One line of I1, as it is sent: `{"top": [...]}`, an item, or `{"end": true, ...}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlanLine {
    Tops(Vec<Top>),
    Item(PlanItem),
    End { files: u64, bytes: u64 },
}

impl Serialize for PlanLine {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PlanLine::Tops(tops) => {
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry("top", tops)?;
                map.end()
            }
            PlanLine::Item(item) => item.serialize(s),
            PlanLine::End { files, bytes } => {
                let mut map = s.serialize_map(Some(3))?;
                map.serialize_entry("end", &true)?;
                map.serialize_entry("files", files)?;
                map.serialize_entry("bytes", bytes)?;
                map.end()
            }
        }
    }
}

/// A path the plan was asked for: what it is and whether its drive has a trash, or why it
/// cannot be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Top {
    pub path: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TransferKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "item_error")]
    pub error: Option<ItemError>,
}

/// One item under a top (the top itself at `rel` ""), or why it cannot be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlanItem {
    pub top: usize,
    pub rel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TransferKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtime: Option<i64>,
    /// Left out for a link and an error; `Some(None)` (sent as `null`) where the OS has no
    /// permission bits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Option<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "item_error")]
    pub error: Option<ItemError>,
}

impl PlanItem {
    fn new(top: usize, rel: String) -> PlanItem {
        PlanItem {
            top,
            rel,
            kind: None,
            size: None,
            mtime: None,
            mode: None,
            target: None,
            error: None,
        }
    }

    fn failed(top: usize, rel: String, error: ItemError) -> PlanItem {
        PlanItem {
            error: Some(error),
            ..PlanItem::new(top, rel)
        }
    }
}

fn item_error<S: Serializer>(e: &Option<ItemError>, s: S) -> Result<S::Ok, S::Error> {
    match e {
        Some(e) => e.to_json().serialize(s),
        None => s.serialize_none(),
    }
}

/// Every line of I1 for `paths` (already normalized), sent as the walk goes. The walk stops
/// when the receiver is dropped.
pub(crate) fn plan(state: &AppState, paths: Vec<PathBuf>) -> mpsc::Receiver<PlanLine> {
    let (tx, rx) = mpsc::channel(PLAN_QUEUE);
    let trash = state.files.trash.clone();
    tokio::task::spawn_blocking(move || {
        let _ = walk_plan(
            &paths,
            |top| trash.can_hold(top),
            |line| tx.blocking_send(line).is_ok(),
        );
    });
    rx
}

/// The reader went away.
struct Gone;

/// Sends each line of the plan of `paths` to `send`, which says whether to go on.
fn walk_plan(
    paths: &[PathBuf],
    can_hold: impl Fn(&Path) -> bool,
    mut send: impl FnMut(PlanLine) -> bool,
) -> Result<(), Gone> {
    let mut send = |line| if send(line) { Ok(()) } else { Err(Gone) };
    let tops: Vec<Top> = paths.iter().map(|p| top_of(p, &can_hold)).collect();
    let usable: Vec<bool> = tops.iter().map(|t| t.error.is_none()).collect();
    send(PlanLine::Tops(tops))?;
    let (mut files, mut bytes) = (0u64, 0u64);
    for (index, path) in paths.iter().enumerate() {
        if !usable[index] {
            continue;
        }
        for found in walk_no_follow_with_paths(path) {
            let item = match found {
                Ok(entry) => item_of(index, &entry.path, entry.rel, entry.kind, entry.len),
                Err((at, e)) => PlanItem::failed(index, rel_of(path, &at), ItemError::from_io(&e)),
            };
            if item.error.is_none() {
                match item.kind {
                    Some(TransferKind::File) => {
                        files += 1;
                        bytes += item.size.unwrap_or(0);
                    }
                    Some(TransferKind::Link) => files += 1,
                    _ => {}
                }
            }
            send(PlanLine::Item(item))?;
        }
    }
    send(PlanLine::End { files, bytes })
}

fn top_of(path: &Path, can_hold: impl Fn(&Path) -> bool) -> Top {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut top = Top {
        path: path.to_string_lossy().into_owned(),
        name,
        kind: None,
        trash: None,
        error: None,
    };
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            top.kind = Some(if ft.is_symlink() {
                TransferKind::Link
            } else if ft.is_dir() {
                TransferKind::Dir
            } else {
                TransferKind::File
            });
            top.trash = Some(can_hold(path));
        }
        Err(e) => top.error = Some(ItemError::from_io(&e)),
    }
    top
}

fn item_of(top: usize, path: &Path, rel: String, kind: EntryKind, len: u64) -> PlanItem {
    let mut item = PlanItem::new(top, rel);
    match kind {
        EntryKind::Link => match fs::read_link(path) {
            Ok(target) => {
                item.kind = Some(TransferKind::Link);
                item.target = Some(target.to_string_lossy().into_owned());
            }
            Err(e) => item.error = Some(ItemError::from_io(&e)),
        },
        EntryKind::Dir | EntryKind::File => match fs::symlink_metadata(path) {
            Ok(meta) => {
                let is_file = kind == EntryKind::File;
                item.kind = Some(if is_file {
                    TransferKind::File
                } else {
                    TransferKind::Dir
                });
                item.size = is_file.then_some(len);
                item.mtime = Some(crate::files::millis(meta.modified()));
                item.mode = Some(hub_platform::unix_mode(&meta));
            }
            Err(e) => item.error = Some(ItemError::from_io(&e)),
        },
        EntryKind::Other => {
            item.error = Some(ItemError::new(ItemCode::Failed, "not a regular file"));
        }
    }
    item
}

/// `at` under `top`, `/` between its parts; "" for `top` itself.
fn rel_of(top: &Path, at: &Path) -> String {
    at.strip_prefix(top)
        .map(|rest| {
            rest.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

/// `POST /api/files/transfer/plan {"paths": [...]}`: the plan as NDJSON, one line each.
pub(crate) async fn post_plan(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match plan_paths(&state, auth.as_deref(), &headers, body) {
        Ok(paths) => ndjson(plan(&state, paths)),
        Err(e) => e.into_response(),
    }
}

fn plan_paths(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Vec<PathBuf>, ApiError> {
    crate::files::allow_files(auth, headers)?;
    let body = crate::body::object(body)?;
    let raw = crate::files::trash::string_list(&body, "paths")?;
    let home = home(state, "plan a transfer")?;
    raw.iter().map(|p| absolute(p, home)).collect()
}

fn home<'a>(state: &'a AppState, context: &str) -> Result<&'a Path, ApiError> {
    state
        .config
        .home
        .as_deref()
        .ok_or_else(|| state.internal(context, hub_platform::NO_HOME_MESSAGE))
}

/// `raw` normalized; anything but an absolute path is `400 BAD_REQUEST`.
fn absolute(raw: &str, home: &Path) -> Result<PathBuf, ApiError> {
    crate::files::normalize_path(raw, home)
        .map_err(|_| ApiError::bad_request(format!("Not an absolute path: {raw}")))
}

fn ndjson(lines: mpsc::Receiver<PlanLine>) -> Response {
    let stream = futures_util::stream::unfold(lines, |mut lines| async move {
        let line = lines.recv().await?;
        let bytes = serde_json::to_vec(&line).map(|mut b| {
            b.push(b'\n');
            Bytes::from(b)
        });
        Some((bytes, lines))
    });
    let mut resp = Body::from_stream(stream).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    resp
}

/// A file opened for I2: its size and modification time when it was opened, and its bytes from
/// the offset on. The body ends in an error when the file was not the same at the end.
pub(crate) struct Reading {
    pub size: u64,
    pub mtime: i64,
    pub body: Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>,
}

/// The regular file at `path` (never through a link), opened, with its metadata then.
fn open_file(path: &Path) -> Result<(fs::File, fs::Metadata), ApiError> {
    let meta = fs::symlink_metadata(path).map_err(|e| ItemError::from_io(&e).into_api())?;
    if !meta.file_type().is_file() {
        return Err(crate::files::FileError::NotAFile.into_api());
    }
    let file = fs::File::open(path).map_err(|e| ItemError::from_io(&e).into_api())?;
    let meta = file
        .metadata()
        .map_err(|e| ItemError::from_io(&e).into_api())?;
    Ok((file, meta))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()).into_api())?
}

/// Whether the item at `path` is no longer the file of `size` and `mtime`.
async fn differs(path: &Path, size: u64, mtime: i64) -> bool {
    match tokio::fs::symlink_metadata(path).await {
        Ok(now) => now.len() != size || crate::files::millis(now.modified()) != mtime,
        Err(_) => true,
    }
}

/// The file at `path` from `offset` to its end as it was opened.
pub(crate) async fn open_read(path: &Path, offset: u64) -> Result<Reading, ApiError> {
    let at = path.to_path_buf();
    let (file, meta) = blocking(move || open_file(&at)).await?;
    let size = meta.len();
    let mtime = crate::files::millis(meta.modified());
    if offset > size {
        return Err(ApiError::new(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "RANGE_NOT_SATISFIABLE",
            format!("The file has only {size} bytes."),
        ));
    }
    let mut file = tokio::fs::File::from_std(file);
    file.seek(io::SeekFrom::Start(offset))
        .await
        .map_err(|e| ItemError::from_io(&e).into_api())?;
    let state = ReadState {
        file,
        path: path.to_path_buf(),
        size,
        mtime,
        left: size - offset,
        done: false,
    };
    let body = futures_util::stream::unfold(state, |mut st| async move {
        if st.done {
            return None;
        }
        if st.left > 0 {
            let mut buf = vec![0u8; CHUNK.min(usize::try_from(st.left).unwrap_or(CHUNK))];
            return match st.file.read(&mut buf).await {
                Ok(0) => {
                    st.done = true;
                    Some((Err(changed_error()), st))
                }
                Ok(n) => {
                    buf.truncate(n);
                    st.left -= n as u64;
                    Some((Ok(Bytes::from(buf)), st))
                }
                Err(e) => {
                    st.done = true;
                    Some((Err(e), st))
                }
            };
        }
        // An error, not a plain end: hyper then cuts the answer off short of its
        // Content-Length, and the reader sees it was not complete.
        st.done = true;
        if differs(&st.path, st.size, st.mtime).await {
            Some((Err(changed_error()), st))
        } else {
            None
        }
    });
    Ok(Reading {
        size,
        mtime,
        body: Box::pin(body),
    })
}

struct ReadState {
    file: tokio::fs::File,
    path: PathBuf,
    size: u64,
    mtime: i64,
    left: u64,
    done: bool,
}

fn changed_error() -> io::Error {
    io::Error::other(ItemError::changed().message)
}

/// The SHA-256 of a file, with its size and modification time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Hashed {
    pub sha256: String,
    pub size: u64,
    pub mtime: i64,
}

/// The SHA-256 of the file at `path`; `409 CHANGED` when it was not the same at the end.
pub(crate) async fn hash(path: &Path) -> Result<Hashed, ApiError> {
    hash_with(path, || {}).await
}

/// [`hash`], calling `after_first_chunk` once the first piece was read, so a test can change the
/// file then.
async fn hash_with(
    path: &Path,
    after_first_chunk: impl FnOnce() + Send + 'static,
) -> Result<Hashed, ApiError> {
    let at = path.to_path_buf();
    let (digest, size, mtime) = blocking(move || {
        let (mut file, meta) = open_file(&at)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; CHUNK];
        let mut hook = Some(after_first_chunk);
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| ItemError::from_io(&e).into_api())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            if let Some(hook) = hook.take() {
                hook();
            }
        }
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok((digest, meta.len(), crate::files::millis(meta.modified())))
    })
    .await?;
    if differs(path, size, mtime).await {
        return Err(ItemError::changed().into_api());
    }
    Ok(Hashed {
        sha256: digest,
        size,
        mtime,
    })
}

/// `GET /api/files/transfer/read?path=<abs>&offset=<n>`: the file from `offset` on.
pub(crate) async fn get_read(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<HashMap<String, String>>, QueryRejection>,
) -> Response {
    let opened = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
        let Ok(Query(query)) = query else {
            return Err(ApiError::bad_request("Bad query."));
        };
        let path = absolute(
            query.get("path").map_or("", String::as_str),
            home(&state, "read a file")?,
        )?;
        let Some(offset) = query.get("offset") else {
            return Err(ApiError::bad_request("\"offset\" is needed."));
        };
        let offset = crate::files::count_param(Some(offset), 0)?;
        open_read(&path, offset).await.map(|r| (r, offset))
    };
    let (reading, offset) = match opened.await {
        Ok(opened) => opened,
        Err(e) => return e.into_response(),
    };
    let mut resp = Body::from_stream(reading.body).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from(reading.size - offset),
    );
    h.insert(SIZE_HEADER, HeaderValue::from(reading.size));
    h.insert(MTIME_HEADER, HeaderValue::from(reading.mtime));
    resp
}

/// `POST /api/files/transfer/hash {"path"}`: `{"sha256", "size", "mtime"}`.
pub(crate) async fn post_hash(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let hashed = async {
        crate::files::allow_files(auth.as_deref(), &headers)?;
        let body = crate::body::object(body)?;
        let raw = crate::body::string_field(&body, "path")?;
        let path = absolute(raw, home(&state, "hash a file")?)?;
        hash(&path).await
    };
    match hashed.await {
        Ok(hashed) => Json(hashed).into_response(),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests;
