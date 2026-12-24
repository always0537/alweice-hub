//! Uploading files (PRD-38): `POST /api/files/upload/plan` (I14) checks the names and conflicts
//! of an upload before anything is sent; `PUT /api/files/upload` (I15) streams one file into a
//! part file and puts it at its name only once it is whole (ADR-38-3).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{BoxError, Extension, Json};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::list::{Kind, ListError};
use crate::files::manage::Os;
use crate::files::manage::conflicts::{self, Incoming, existing_kind};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::names;
use crate::files::manage::place::{OnExists, write_part_then_place};
use crate::files::manage::protect::{Protected, path_locked, protected};
use crate::files::trash::Reason;
use crate::guard::UPLOAD_HEADER;
use crate::server::AppState;

pub(crate) const PLAN_PATH: &str = "/api/files/upload/plan";
pub(crate) const UPLOAD_PATH: &str = "/api/files/upload";

/// The most items one plan may hold; the web app sends more in several plans.
pub(crate) const MAX_PLAN_ITEMS: usize = 5000;

/// One item of a plan, by its path under the destination (`/` between parts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanItem {
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub dest: String,
    pub items: Vec<PlanItem>,
}

/// Whether `rel` is a path under the destination: no empty part, `.` or `..`, which could lead
/// out of it.
pub(crate) fn rel_ok(rel: &str) -> bool {
    rel.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `rel` with each part made usable on `os` (decision 25).
pub(crate) fn target(os: Os, rel: &str) -> String {
    rel.split('/')
        .map(|part| names::sanitize(os, part))
        .collect::<Vec<_>>()
        .join("/")
}

/// `{"dest", "items": [{"rel", "kind", "size"}]}`, at most [`MAX_PLAN_ITEMS`] items.
pub(crate) fn parse_plan(body: &Map<String, Value>) -> Result<Plan, ApiError> {
    let dest = crate::body::string_field(body, "dest")?.to_string();
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request("\"items\" must be a list."))?;
    if items.len() > MAX_PLAN_ITEMS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_PLAN_ITEMS} items can be checked at a time."
        )));
    }
    let items = items.iter().map(parse_item).collect::<Result<_, _>>()?;
    Ok(Plan { dest, items })
}

fn parse_item(v: &Value) -> Result<PlanItem, ApiError> {
    let bad = || {
        ApiError::bad_request(
            "Each item needs a path inside the folder, a kind (file or dir) and a size.",
        )
    };
    let rel = v
        .get("rel")
        .and_then(Value::as_str)
        .filter(|rel| rel_ok(rel))
        .ok_or_else(bad)?;
    let is_dir = match v.get("kind").and_then(Value::as_str) {
        Some("file") => false,
        Some("dir") => true,
        _ => return Err(bad()),
    };
    // Not used: only checked, so a client's mistake shows up here.
    v.get("size").and_then(Value::as_u64).ok_or_else(bad)?;
    Ok(PlanItem {
        rel: rel.to_string(),
        is_dir,
    })
}

/// `POST /api/files/upload/plan`: `200 {"items": [{"rel", "target", "renamed"}], "conflicts":
/// [{"rel", "existing", "incoming"}]}`. Creates nothing.
pub(crate) async fn plan(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match run_plan(&state, auth.as_deref(), &headers, body).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run_plan(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Value, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let body = crate::body::object(body)?;
    let plan = parse_plan(&body)?;
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("check an upload", hub_platform::NO_HOME_MESSAGE));
    };
    let dest = crate::files::normalize_path(&plan.dest, &home)?;
    let protected = protected(state).await?;
    tokio::task::spawn_blocking(move || check_plan(&protected, &dest, &plan.items))
        .await
        .map_err(|e| state.internal("check an upload", e))?
}

fn check_plan(protected: &Protected, dest: &Path, items: &[PlanItem]) -> Result<Value, ApiError> {
    match fs::metadata(dest) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(ListError::NotADir.into_api()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ListError::NotFound.into_api()),
        Err(e) => return Err(ItemError::from_io(&e).into_api()),
    }
    if let Some(lock) = protected.inside_lock_kind(dest) {
        return Err(path_locked(lock));
    }
    let os = hub_platform::host_os();
    let incoming: Vec<Incoming> = items
        .iter()
        .map(|item| Incoming {
            rel: target(os, &item.rel),
            is_dir: item.is_dir,
        })
        .collect();
    let answered: Vec<Value> = items
        .iter()
        .zip(&incoming)
        .map(|(item, to)| json!({"rel": item.rel, "target": to.rel, "renamed": to.rel != item.rel}))
        .collect();
    Ok(json!({
        "items": answered,
        "conflicts": conflicts::find(dest, &incoming),
    }))
}

/// How long an upload may go without a byte before it counts as stopped (D3).
pub(crate) const IDLE: Duration = Duration::from_secs(60);

pub(crate) const STOPPED: &str = "The upload stopped.";
/// How many `name (n)` are tried for a folder kept beside a file before giving up.
const KEEP_BOTH_TRIES: usize = 10_000;

/// `data`, failing with `TimedOut` once nothing comes for `idle`. With `throttle`, each chunk
/// is handed on no faster than that many bytes a second; that wait is not idle time. Ends after
/// its first error.
pub(crate) fn idle_limited<S, E>(
    data: S,
    idle: Duration,
    throttle: Option<u64>,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static
where
    S: Stream<Item = Result<Bytes, E>> + Unpin + Send + 'static,
    E: Into<BoxError>,
{
    let start = tokio::time::Instant::now();
    futures_util::stream::unfold(Some((data, 0u64)), move |state| async move {
        let (mut data, sent) = state?;
        let chunk = match tokio::time::timeout(idle, data.next()).await {
            Err(_) => {
                let e = io::Error::new(io::ErrorKind::TimedOut, "no data came for too long");
                return Some((Err(e), None));
            }
            Ok(None) => return None,
            Ok(Some(Err(e))) => return Some((Err(io::Error::other(e)), None)),
            Ok(Some(Ok(chunk))) => chunk,
        };
        let sent = sent + chunk.len() as u64;
        if let Some(rate) = throttle.filter(|r| *r > 0) {
            let due = Duration::from_secs_f64(sent as f64 / rate as f64);
            tokio::time::sleep_until(start + due).await;
        }
        Some((Ok(chunk), Some((data, sent))))
    })
}

/// What to do when the name is taken (decision 16; `keep` names it in [`write_part_then_place`],
/// D1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Conflict {
    Replace,
    Keep,
    Fail,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UploadQuery {
    path: Option<String>,
    conflict: Option<String>,
    dir: Option<String>,
}

/// One upload's request, checked.
struct Asked {
    path: String,
    conflict: Conflict,
    is_dir: bool,
    len: u64,
}

/// Exactly one `X-Alweice-Upload: 1`, or `400 BAD_REQUEST`.
pub(crate) fn check_upload_mark(headers: &HeaderMap) -> Result<(), ApiError> {
    let mut marks = headers.get_all(UPLOAD_HEADER).iter();
    if !matches!((marks.next(), marks.next()), (Some(v), None) if v.as_bytes() == b"1") {
        return Err(ApiError::bad_request(
            "An upload needs X-Alweice-Upload: 1.",
        ));
    }
    Ok(())
}

/// [`check_upload_mark`] and `Content-Type: application/octet-stream`, or `400 BAD_REQUEST`.
pub(crate) fn check_upload_headers(headers: &HeaderMap) -> Result<(), ApiError> {
    check_upload_mark(headers)?;
    let octets = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|media| {
            media
                .trim()
                .eq_ignore_ascii_case("application/octet-stream")
        });
    if !octets {
        return Err(ApiError::bad_request(
            "An upload's Content-Type must be application/octet-stream.",
        ));
    }
    Ok(())
}

/// The upload headers ([`check_upload_headers`] and a `Content-Length`) and the query, or
/// `400 BAD_REQUEST`.
fn read_request(
    headers: &HeaderMap,
    query: Result<Query<UploadQuery>, QueryRejection>,
) -> Result<Asked, ApiError> {
    check_upload_headers(headers)?;
    let len = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| ApiError::bad_request("An upload needs a Content-Length."))?;
    let Ok(Query(query)) = query else {
        return Err(ApiError::bad_request("Bad query."));
    };
    let path = query
        .path
        .ok_or_else(|| ApiError::bad_request("\"path\" is missing."))?;
    let conflict = match query.conflict.as_deref() {
        Some("replace") => Conflict::Replace,
        Some("keep") => Conflict::Keep,
        Some("fail") => Conflict::Fail,
        _ => {
            return Err(ApiError::bad_request(
                "\"conflict\" must be replace, keep or fail.",
            ));
        }
    };
    let is_dir = match query.dir.as_deref() {
        None => false,
        Some("1") => true,
        Some(_) => return Err(ApiError::bad_request("\"dir\" can only be 1.")),
    };
    if is_dir && len != 0 {
        return Err(ApiError::bad_request("A folder has no content."));
    }
    Ok(Asked {
        path,
        conflict,
        is_dir,
        len,
    })
}

/// `PUT /api/files/upload?path=…&conflict=replace|keep|fail[&dir=1]`, the file's bytes as the
/// body: `200 {"path"}`, with `dirRenamed: {"from", "to"}` when a folder of the path was kept
/// beside a file of its name.
pub(crate) async fn upload(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<UploadQuery>, QueryRejection>,
    body: Body,
) -> Response {
    match run_upload(&state, auth.as_deref(), &headers, query, body).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run_upload(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    query: Result<Query<UploadQuery>, QueryRejection>,
    body: Body,
) -> Result<Value, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let asked = read_request(headers, query)?;
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("upload a file", hub_platform::NO_HOME_MESSAGE));
    };
    let path = crate::files::normalize_path(&asked.path, &home)?;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(ApiError::bad_request("The path must end with a name."));
    };
    let parent = parent.to_path_buf();
    let name = name.to_string_lossy().into_owned();
    names::check(hub_platform::host_os(), &name).map_err(|e| e.into_api(&name))?;
    let protected = protected(state).await?;

    // The folders the item goes in, and for a folder the item itself.
    let folder = if asked.is_dir {
        path.clone()
    } else {
        parent.clone()
    };
    let file_above = blocking(state, move || {
        if let Some(lock) = protected.inside_lock_kind(&parent) {
            return Err(path_locked(lock));
        }
        Ok(first_file(&folder))
    })
    .await?;
    let mut path = path;
    let mut renamed = None;
    if let Some(file) = file_above {
        match asked.conflict {
            Conflict::Fail => return Err(ItemError::skipped_new_conflict().into_api()),
            Conflict::Replace => match state.files.trash.put(&file, Reason::Replaced).await {
                // Gone already: its name is free, as if it had been moved away (DESIGN 32).
                Ok(_)
                | Err(ItemError {
                    code: ItemCode::ItemGone,
                    ..
                }) => {}
                Err(e) => return Err(e.into_api()),
            },
            Conflict::Keep => {
                let from = file.clone();
                let to = blocking(state, move || keep_folder_beside(&from)).await?;
                // Not `join` when nothing is under it: joining "" adds a separator.
                path = match path.strip_prefix(&file) {
                    Ok(under) if !under.as_os_str().is_empty() => to.join(under),
                    _ => to.clone(),
                };
                renamed = Some((file, to));
            }
        }
    }

    let folder = if asked.is_dir {
        path.clone()
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    blocking(state, move || {
        fs::create_dir_all(&folder).map_err(|_| cannot_make_folder())
    })
    .await?;

    let placed = if asked.is_dir {
        path
    } else {
        write_file(state, &path, asked.len, asked.conflict, body).await?
    };
    let mut answer = json!({ "path": placed.to_string_lossy() });
    if let Some((from, to)) = renamed {
        answer["dirRenamed"] = json!({"from": from.to_string_lossy(), "to": to.to_string_lossy()});
    }
    Ok(answer)
}

/// The body written to a part file beside `path`, then put there as `conflict` says.
async fn write_file(
    state: &AppState,
    path: &Path,
    len: u64,
    conflict: Conflict,
    body: Body,
) -> Result<PathBuf, ApiError> {
    let hooks = &state.config.hooks;
    let stopped = Arc::new(AtomicBool::new(false));
    let seen = stopped.clone();
    let data = idle_limited(
        body.into_data_stream(),
        hooks.upload_idle(),
        hooks.upload_throttle(),
    )
    .inspect(move |chunk| {
        if chunk.is_err() {
            seen.store(true, Ordering::Relaxed);
        }
    });
    let reader = tokio_util::io::StreamReader::new(Box::pin(data));
    let on_exists = match conflict {
        Conflict::Replace => OnExists::ReplaceVia(&*state.files.trash),
        Conflict::Keep => OnExists::KeepBoth,
        Conflict::Fail => OnExists::Fail,
    };
    write_part_then_place(path, reader, Some(len), on_exists)
        .await
        .map_err(|e| {
            if stopped.load(Ordering::Relaxed) {
                ApiError::new(StatusCode::BAD_REQUEST, "FAILED", STOPPED)
            } else if e.is_size_mismatch() {
                ApiError::new(StatusCode::BAD_REQUEST, "FAILED", e.message)
            } else {
                e.into_api()
            }
        })
}

/// The first of `dir` and the folders above it, from the top down, that is a file; `None` when
/// none is, or the first one missing comes before any file.
fn first_file(dir: &Path) -> Option<PathBuf> {
    let mut chain: Vec<&Path> = dir.ancestors().collect();
    chain.reverse();
    for at in chain {
        match existing_kind(at) {
            None => return None,
            Some(Kind::Dir) => {}
            Some(Kind::File) => return Some(at.to_path_buf()),
        }
    }
    None
}

/// A new, empty folder beside `file`, named as "keep both" names a folder (`shots (1)`).
pub(crate) fn keep_folder_beside(file: &Path) -> Result<PathBuf, ApiError> {
    let (Some(parent), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(cannot_make_folder());
    };
    let name = name.to_string_lossy().into_owned();
    // Names found taken while making it, as `place::place_keeping_both` keeps them.
    let mut collided: Vec<String> = Vec::new();
    for _ in 0..KEEP_BOTH_TRIES {
        let taken = |c: &str| {
            collided.iter().any(|t| t == c) || fs::symlink_metadata(parent.join(c)).is_ok()
        };
        let candidate = names::keep_both(&name, true, &taken);
        let made = parent.join(&candidate);
        match fs::create_dir(&made) {
            Ok(()) => return Ok(made),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => collided.push(candidate),
            Err(_) => return Err(cannot_make_folder()),
        }
    }
    Err(cannot_make_folder())
}

/// `400 PERMISSION_DENIED`: a folder the upload goes in cannot be made.
fn cannot_make_folder() -> ApiError {
    ItemError::new(ItemCode::PermissionDenied, "permission denied").into_api()
}

async fn blocking<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| state.internal("upload a file", e))?
}

#[cfg(test)]
mod tests;
