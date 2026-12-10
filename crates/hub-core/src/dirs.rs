//! `GET /api/dirs?path=<folder>`: the subfolders of a folder, so the web app can let you pick a
//! folder (a browser cannot read local paths). Only folder names are listed, never files or
//! what is in them. Behind the sign-in gate like every other route.
//!
//! Answer: `{"path": "C:\\Users\\you", "parent": "C:\\Users", "dirs": ["projects", …],
//! "roots": ["C:\\", "D:\\"]}`. No `path` (or an empty one) lists the home folder; `~` works.
//! `parent` is `null` at a root. Errors: 400 `DIR_NOT_ABSOLUTE`, 404 `DIR_NOT_FOUND`,
//! 400 `NOT_A_DIR`, 400 `DIR_UNREADABLE`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::json;

use crate::error::ApiError;
use crate::server::AppState;

pub const DIRS_PATH: &str = "/api/dirs";

/// The most names one answer lists; a bigger folder is cut off (sorted, so the first ones).
const MAX_DIRS: usize = 2000;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(DIRS_PATH, get(list))
}

#[derive(Deserialize)]
struct DirsQuery {
    path: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum ListError {
    NotAbsolute,
    NotFound,
    NotADir,
    Unreadable,
}

impl ListError {
    fn into_api(self) -> ApiError {
        match self {
            ListError::NotAbsolute => ApiError::new(
                StatusCode::BAD_REQUEST,
                "DIR_NOT_ABSOLUTE",
                "Enter a full path, such as C:\\Users\\you or ~/projects.",
            ),
            ListError::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "DIR_NOT_FOUND",
                "That folder does not exist.",
            ),
            ListError::NotADir => ApiError::new(
                StatusCode::BAD_REQUEST,
                "NOT_A_DIR",
                "That is not a folder.",
            ),
            ListError::Unreadable => ApiError::new(
                StatusCode::BAD_REQUEST,
                "DIR_UNREADABLE",
                "Cannot open that folder.",
            ),
        }
    }
}

#[derive(Debug)]
struct Listing {
    path: PathBuf,
    parent: Option<PathBuf>,
    dirs: Vec<String>,
}

/// Lists the subfolders of `raw` (normalized like every folder a user types; empty = `home`).
fn list_dir(raw: &str, home: &Path) -> Result<Listing, ListError> {
    let raw = if raw.trim().is_empty() {
        "~"
    } else {
        raw.trim()
    };
    let path = hub_platform::normalize_dir(raw, home).map_err(|_| ListError::NotAbsolute)?;
    let meta = fs::metadata(&path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => ListError::NotFound,
        _ => ListError::Unreadable,
    })?;
    if !meta.is_dir() {
        return Err(ListError::NotADir);
    }
    let entries = fs::read_dir(&path).map_err(|_| ListError::Unreadable)?;
    let mut dirs: Vec<String> = entries
        .filter_map(Result::ok)
        // `metadata` follows links, so a link to a folder counts as a folder.
        .filter(|e| fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    dirs.sort_by_key(|d| d.to_lowercase());
    dirs.truncate(MAX_DIRS);
    let parent = path.parent().map(Path::to_path_buf);
    Ok(Listing { path, parent, dirs })
}

async fn list(
    State(state): State<Arc<AppState>>,
    query: Result<Query<DirsQuery>, QueryRejection>,
) -> Response {
    let raw = query.ok().and_then(|Query(q)| q.path).unwrap_or_default();
    let Some(home) = state.config.home.clone() else {
        return state
            .internal("list folders", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    // Both touch the disk; checking the drive letter of a lost network share can take seconds.
    let answer = tokio::task::spawn_blocking(move || {
        list_dir(&raw, &home).map(|l| (l, hub_platform::fs_roots()))
    })
    .await;
    match answer {
        Err(e) => state.internal("list folders", e).into_response(),
        Ok(Err(e)) => e.into_api().into_response(),
        Ok(Ok((l, roots))) => Json(json!({
            "path": l.path.to_string_lossy(),
            "parent": l.parent.map(|p| p.to_string_lossy().into_owned()),
            "dirs": l.dirs,
            "roots": roots
                .iter()
                .map(|r| r.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
        }))
        .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_folders_sorted() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fs::create_dir(h.join("beta")).unwrap();
        fs::create_dir(h.join("Alpha")).unwrap();
        fs::create_dir(h.join(".hidden")).unwrap();
        fs::write(h.join("file.txt"), b"x").unwrap();
        let l = list_dir("", h).unwrap();
        assert_eq!(l.dirs, [".hidden", "Alpha", "beta"]);
        assert_eq!(l.path, hub_platform::normalize_dir("~", h).unwrap());
        assert_eq!(l.parent.as_deref(), l.path.parent());
        assert_eq!(list_dir("~/beta", h).unwrap().dirs, Vec::<String>::new());
    }

    #[test]
    fn errors() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fs::write(h.join("file.txt"), b"x").unwrap();
        assert_eq!(
            list_dir("relative/path", h).unwrap_err(),
            ListError::NotAbsolute
        );
        assert_eq!(list_dir("~/missing", h).unwrap_err(), ListError::NotFound);
        assert_eq!(list_dir("~/file.txt", h).unwrap_err(), ListError::NotADir);
    }

    #[test]
    fn roots_exist() {
        let roots = hub_platform::fs_roots();
        assert!(!roots.is_empty());
        assert!(roots.iter().all(|r| r.is_dir() && r.parent().is_none()));
    }
}
