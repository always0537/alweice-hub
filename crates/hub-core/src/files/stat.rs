//! `POST /api/files/stat`: whether each of many paths is a file, a folder or nothing, in one
//! request.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Serialize;
use serde_json::{Value, json};

use crate::auth::Auth;
use crate::body::object;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const STAT_PATH: &str = "/api/files/stat";

/// The most paths one request may hold; the web app sends more in several.
const MAX_PATHS: usize = 200;
/// The largest body taken, below the 64 KiB a forwarding hub reads whole.
const MAX_BODY: usize = 48 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StatItem {
    pub path: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtime: Option<i64>,
}

impl StatItem {
    fn missing(path: String) -> StatItem {
        StatItem {
            path,
            kind: "missing",
            size: None,
            mtime: None,
        }
    }
}

/// A Windows network path (`\\server\share\…`, or `//server/…` before it is normalized).
fn is_unc(raw: &str, normalized: Option<&Path>) -> bool {
    raw.starts_with("\\\\")
        || raw.starts_with("//")
        || normalized.is_some_and(|p| p.to_string_lossy().starts_with("\\\\"))
}

/// What each of `paths` is, in their order, read with `metadata` (which follows links). A path
/// that is relative, or that cannot be read, is `missing` without failing the others. With
/// `probe`, a network path is `missing` without being read: a guess at a path found in text
/// must not make Windows connect to that server and hand it the user's NTLM hash.
pub(crate) fn stat_paths(
    paths: &[String],
    probe: bool,
    home: &Path,
    metadata: impl Fn(&Path) -> io::Result<fs::Metadata>,
) -> Vec<StatItem> {
    paths
        .iter()
        .map(|raw| {
            let normalized = hub_platform::normalize_dir(raw, home).ok();
            if probe && is_unc(raw, normalized.as_deref()) {
                let shown = normalized.map_or_else(|| raw.clone(), |p| p.to_string_lossy().into());
                return StatItem::missing(shown);
            }
            let Some(path) = normalized else {
                return StatItem::missing(raw.clone());
            };
            let shown = path.to_string_lossy().into_owned();
            match metadata(&path) {
                Ok(meta) if meta.is_dir() => StatItem {
                    path: shown,
                    kind: "dir",
                    size: None,
                    mtime: Some(super::millis(meta.modified())),
                },
                Ok(meta) => StatItem {
                    path: shown,
                    kind: "file",
                    size: Some(meta.len()),
                    mtime: Some(super::millis(meta.modified())),
                },
                Err(_) => StatItem::missing(shown),
            }
        })
        .collect()
}

/// The paths and `probe` of a request body, or the 400 to send.
fn read_body(body: Result<Bytes, BytesRejection>) -> Result<(Vec<String>, bool), ApiError> {
    if body.as_ref().is_ok_and(|b| b.len() > MAX_BODY) {
        return Err(ApiError::bad_request(
            "Too much at once: send the paths in smaller batches.",
        ));
    }
    let body = object(body)?;
    let paths = body
        .get("paths")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .map(|p| p.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| ApiError::bad_request("\"paths\" must be a list of strings."))?;
    if paths.len() > MAX_PATHS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_PATHS} paths at once."
        )));
    }
    let probe = match body.get("probe") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::bad_request("\"probe\" must be true or false.")),
    };
    Ok((paths, probe))
}

/// `POST /api/files/stat` with `{"paths": [...], "probe": false}`.
pub(crate) async fn stat(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let (paths, probe) = match read_body(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let Some(home) = state.config.home.clone() else {
        return state
            .internal("stat paths", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    let items =
        tokio::task::spawn_blocking(move || stat_paths(&paths, probe, &home, |p| fs::metadata(p)))
            .await;
    match items {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => state.internal("stat paths", e).into_response(),
    }
}
