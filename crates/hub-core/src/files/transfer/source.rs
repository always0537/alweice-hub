//! The source side of a transfer (PRD-39 C1a), on the machine the files leave: the plan of
//! what to send (I1). The routes and the transfer engine on this machine use the same
//! functions.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use tokio::sync::mpsc;

use super::TransferKind;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::place::{EntryKind, walk_no_follow_with_paths};
use crate::server::AppState;

/// How many plan lines wait for the reader before the walk pauses.
const PLAN_QUEUE: usize = 256;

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

#[cfg(test)]
mod tests;
