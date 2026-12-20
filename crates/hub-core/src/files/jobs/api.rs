//! `/api/files/jobs` (I12): starting a copy or move, answering its conflicts, cancelling it,
//! and the list of jobs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{Value, json};

use super::{Job, JobError, Op};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::list::ListError;
use crate::files::manage::conflicts::parse_answers;
use crate::files::manage::protect::{path_locked, protected};
use crate::files::trash::MAX_ITEMS;
use crate::server::AppState;

pub(crate) const JOBS_PATH: &str = "/api/files/jobs";
pub(crate) const ANSWER_PATH: &str = "/api/files/jobs/{id}/answer";
pub(crate) const CANCEL_PATH: &str = "/api/files/jobs/{id}/cancel";
pub(crate) const DISMISS_PATH: &str = "/api/files/jobs/{id}/dismiss";

fn answer_with(result: Result<Value, ApiError>) -> Response {
    match result {
        Ok(body) => Json(body).into_response(),
        Err(e) => e.into_response(),
    }
}

fn job_body(job: &Job) -> Value {
    json!({ "job": job.to_json() })
}

impl JobError {
    fn into_api(self) -> ApiError {
        match self {
            JobError::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "JOB_NOT_FOUND",
                "This paste is no longer running.",
            ),
            JobError::NotAsking => ApiError::new(
                StatusCode::CONFLICT,
                "JOB_NOT_ASKING",
                "This paste is no longer waiting for an answer.",
            ),
        }
    }
}

/// `GET /api/files/jobs`: `{"jobs": [...]}`, running and finished, in the order they started.
pub(crate) async fn list(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    answer_with(
        crate::files::allow_files(auth.as_deref(), &headers).map(|()| {
            let jobs: Vec<Value> = state.files.jobs.list().iter().map(Job::to_json).collect();
            json!({ "jobs": jobs })
        }),
    )
}

/// `POST /api/files/jobs` with `{"op": "copy" | "move", "sources": [...], "dest": <folder>}`:
/// `200 {"job"}` at once; the job goes on in the background.
pub(crate) async fn start(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    answer_with(start_job(&state, auth.as_deref(), &headers, body).await)
}

async fn start_job(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Value, ApiError> {
    crate::files::allow_files(auth, headers)?;
    let body = crate::body::object(body)?;
    let op = match body.get("op").and_then(Value::as_str) {
        Some("copy") => Op::Copy,
        Some("move") => Op::Move,
        _ => return Err(ApiError::bad_request("\"op\" must be copy or move.")),
    };
    let raw = sources(&body)?;
    let raw_dest = crate::body::string_field(&body, "dest")?;
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("start a paste", hub_platform::NO_HOME_MESSAGE));
    };
    let dest = crate::files::normalize_path(raw_dest, &home)?;
    let sources = raw
        .iter()
        .map(|p| crate::files::normalize_path(p, &home))
        .collect::<Result<Vec<_>, _>>()?;
    let protected = protected(state).await?;
    let checked = {
        let (dest, sources) = (dest.clone(), sources.clone());
        tokio::task::spawn_blocking(move || {
            check_dest(&dest)?;
            if let Some(lock) = protected.inside_lock_kind(&dest) {
                return Err(path_locked(lock));
            }
            check_sources(op, &sources, &dest)
        })
        .await
        .map_err(|e| state.internal("start a paste", e))?
    };
    let nothing_to_do = checked?;
    let job = state.files.jobs.start(op, sources, dest, nothing_to_do);
    Ok(job_body(&job))
}

/// `body["sources"]`: 1 to [`MAX_ITEMS`] strings.
fn sources(body: &serde_json::Map<String, Value>) -> Result<Vec<&str>, ApiError> {
    let list: Option<Vec<&str>> = body
        .get("sources")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(Value::as_str).collect());
    match list {
        Some(list) if !list.is_empty() && list.len() <= MAX_ITEMS => Ok(list),
        _ => Err(ApiError::bad_request(format!(
            "\"sources\" must be a list of 1 to {MAX_ITEMS} paths."
        ))),
    }
}

fn check_dest(dest: &Path) -> Result<(), ApiError> {
    match fs::metadata(dest) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(ListError::NotADir.into_api()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(ListError::NotFound.into_api()),
        Err(_) => Err(ListError::Unreadable.into_api()),
    }
}

/// The item at `path` as one spelling: its folder resolved, the item itself not, so a link is
/// judged by where it is rather than by what it points to (decision 26).
fn resolved(path: &Path) -> Option<PathBuf> {
    let (parent, name) = (path.parent()?, path.file_name()?);
    fs::symlink_metadata(path).ok()?;
    let item = fs::canonicalize(parent).ok()?.join(name);
    match fs::symlink_metadata(&item) {
        Ok(meta) if meta.is_dir() => fs::canonicalize(&item).ok(),
        _ => Some(item),
    }
}

/// Refuses a source that `dest` is or is under; says whether every source of a move is in
/// `dest` already, which leaves nothing to do.
fn check_sources(op: Op, sources: &[PathBuf], dest: &Path) -> Result<bool, ApiError> {
    let dest_real = fs::canonicalize(dest).map_err(|_| ListError::NotFound.into_api())?;
    let mut all_here = true;
    for source in sources {
        if let Some(real) = resolved(source)
            && dest_real.starts_with(&real)
        {
            let message = match op {
                Op::Move => "Can't move a folder into itself.",
                Op::Copy => "Can't copy a folder into itself.",
            };
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INTO_ITSELF",
                message,
            ));
        }
        let here = source
            .parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .is_some_and(|p| p == dest_real);
        all_here &= here;
    }
    Ok(op == Op::Move && all_here)
}

/// `POST /api/files/jobs/{id}/answer` with `{"answers": {"<rel>": "replace" | "keep" |
/// "skip"}}`: `200 {"job"}`, which then runs.
pub(crate) async fn answer(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    answer_with(give_answers(&state, &id, auth.as_deref(), &headers, body))
}

fn give_answers(
    state: &AppState,
    id: &str,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Value, ApiError> {
    crate::files::allow_files(auth, headers)?;
    let body = crate::body::object(body)?;
    let answers = parse_answers(body.get("answers").unwrap_or(&Value::Null))?;
    state
        .files
        .jobs
        .answer(id, answers)
        .map(|job| job_body(&job))
        .map_err(JobError::into_api)
}

/// `POST /api/files/jobs/{id}/cancel`: `200 {"job"}`. A finished job stays as it is.
pub(crate) async fn cancel(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    answer_with(
        crate::files::allow_files(auth.as_deref(), &headers).and_then(|()| {
            state
                .files
                .jobs
                .cancel(&id)
                .map(|job| job_body(&job))
                .map_err(JobError::into_api)
        }),
    )
}

/// `POST /api/files/jobs/{id}/dismiss`: `200 {}`; a job still going stays on the list.
pub(crate) async fn dismiss(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    answer_with(
        crate::files::allow_files(auth.as_deref(), &headers).and_then(|()| {
            state
                .files
                .jobs
                .dismiss(&id)
                .map(|()| json!({}))
                .map_err(JobError::into_api)
        }),
    )
}
