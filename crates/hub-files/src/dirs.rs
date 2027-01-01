use std::path::{Path, PathBuf};

use axum::Json;
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hub_base::error::ApiError;
use serde::Deserialize;
use serde_json::json;

use crate::FilesState;
use crate::list::{Kind, ListError, list_entries};

pub const DIRS_PATH: &str = "/api/dirs";

const MAX_DIRS: usize = 2000;

pub(crate) fn routes() -> Router<FilesState> {
    Router::new().route(DIRS_PATH, get(list))
}

#[derive(Deserialize)]
struct DirsQuery {
    path: Option<String>,
}

#[derive(Debug)]
struct Listing {
    path: PathBuf,
    parent: Option<PathBuf>,
    dirs: Vec<String>,
}

fn list_dir(raw: &str, home: &Path) -> Result<Listing, ListError> {
    let raw = if raw.trim().is_empty() {
        "~"
    } else {
        raw.trim()
    };
    let path = hub_platform::normalize_dir(raw, home).map_err(|_| ListError::NotAbsolute)?;
    let listing = list_entries(&path)?;
    let mut dirs: Vec<String> = listing
        .entries
        .into_iter()
        .filter(|e| e.kind == Kind::Dir)
        .map(|e| e.name)
        .collect();
    dirs.truncate(MAX_DIRS);
    Ok(Listing {
        path: listing.path,
        parent: listing.parent,
        dirs,
    })
}

impl FilesState {
    async fn in_dir<T: Send + 'static>(
        &self,
        raw: String,
        look: impl FnOnce(Listing) -> T + Send + 'static,
    ) -> Result<T, ApiError> {
        let home = self.config.home.clone();
        let home =
            home.ok_or_else(|| self.internal("list folders", hub_platform::NO_HOME_MESSAGE))?;
        // Checking the drive letter of a lost network share can take seconds.
        let looked = tokio::task::spawn_blocking(move || list_dir(&raw, &home).map(look));
        let looked = looked.await.map_err(|e| self.internal("list folders", e))?;
        looked.map_err(ListError::into_api)
    }

    pub async fn check_dir(&self, raw: &str) -> Result<PathBuf, ApiError> {
        self.in_dir(raw.to_string(), |listing| listing.path).await
    }
}

async fn list(
    State(state): State<FilesState>,
    query: Result<Query<DirsQuery>, QueryRejection>,
) -> Response {
    let raw = query.ok().and_then(|Query(q)| q.path).unwrap_or_default();
    let listed = state.in_dir(raw, |listing| (listing, hub_platform::fs_roots()));
    match listed.await {
        Err(e) => e.into_response(),
        Ok((l, roots)) => Json(json!({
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
    use std::fs;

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
