//! `/api/files/*` (PRD-37, PRD-38): reading and changing this machine's files for the web app's
//! file panel.
//!
//! The routes are for a browser only ([`allow_files`]): a sign-in cookie, or the
//! token together with the marker another hub adds when it forwards a browser's request
//! (ADR-37-3). The file links and html preview tokens take this core's sign-in cookie alone; an
//! html preview (`/files-view/…`) is read with its token instead ([`view`]). Answers, errors
//! included, are never cached: what is in a file stays out of the browser's HTTP cache.

pub(crate) mod content;
pub(crate) mod download;
pub(crate) mod edit;
pub(crate) mod jobs;
mod link;
pub(crate) mod list;
pub(crate) mod manage;
mod roots;
mod stat;
pub(crate) mod transfer;
pub(crate) mod trash;
pub(crate) mod upload;
pub(crate) mod view;
pub(crate) mod watch;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;
use list::ListError;

/// The header another hub adds to a browser's request it forwards here. Anyone can add it, so it
/// only keeps a script that copies the web app's requests from reading files with the token; a
/// program that can read the token file can read the disk anyway.
pub(crate) const VIA_HEADER: &str = "x-alweice-via";
pub(crate) const VIA_BROWSER: &str = "browser";

/// What the routes keep between requests.
pub(crate) struct Files {
    link_key: link::LinkKey,
    view_tokens: view::ViewTokens,
    pub(crate) watch: Arc<watch::FileWatch>,
    batches: download::batch::Batches,
    /// What is deleted or replaced goes here (PRD-38).
    pub(crate) trash: Arc<trash::Trash>,
    /// Copies and moves running in the background (PRD-38).
    pub(crate) jobs: Arc<jobs::Jobs>,
    /// The parts of files coming from another machine, one writer each (PRD-39).
    pub(crate) transfer_parts: Arc<transfer::target::Parts>,
    /// The files being saved from the editor (PRD-40).
    edits: Arc<edit::save::Turns>,
}

/// What the trash and the jobs need to be made.
pub(crate) struct TrashSetup {
    pub db: crate::server::Db,
    pub clock: Arc<dyn crate::clock::Clock>,
    pub data_dir: PathBuf,
    pub home: Option<PathBuf>,
    pub volumes: Arc<dyn trash::Volumes>,
    pub publish: trash::events::Publish,
}

impl Files {
    /// Starts the trash's event task: call it in a Tokio runtime.
    pub(crate) fn new(log: crate::log::Log, setup: TrashSetup) -> Files {
        let trash = trash::Trash::new(
            setup.db.clone(),
            setup.clock.clone(),
            setup.data_dir.clone(),
            setup.home.clone(),
            setup.volumes.clone(),
            setup.publish.clone(),
            log.clone(),
        );
        let roots = roots::Deps {
            db: setup.db.clone(),
            home: setup.home.clone(),
            log: log.clone(),
        };
        let protected: jobs::MakeProtected = {
            let (db, data_dir, home) = (setup.db, setup.data_dir, setup.home);
            Arc::new(move || {
                let (db, data_dir, home) = (db.clone(), data_dir.clone(), home.clone());
                Box::pin(async move {
                    let home = home.ok_or_else(|| hub_platform::NO_HOME_MESSAGE.to_string())?;
                    manage::protect::current(&db, data_dir, home).await
                })
            })
        };
        Files {
            link_key: link::LinkKey::default(),
            view_tokens: view::ViewTokens::default(),
            watch: Arc::new(watch::FileWatch::new(log)),
            batches: download::batch::Batches::default(),
            jobs: jobs::Jobs::new(
                trash.clone(),
                protected,
                trash.volumes().clone(),
                setup.publish,
                setup.clock,
                roots,
            ),
            trash,
            transfer_parts: Arc::default(),
            edits: Arc::default(),
        }
    }
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(list::LIST_PATH, axum::routing::get(list::list))
        .route(
            roots::ROOTS_PATH,
            axum::routing::get(roots::list).post(roots::add),
        )
        .route(stat::STAT_PATH, axum::routing::post(stat::stat))
        .route(content::CONTENT_PATH, axum::routing::get(content::content))
        .route(content::RAW_PATH, axum::routing::get(content::raw))
        .route(
            edit::EDIT_PATH,
            axum::routing::get(edit::read::read).put(edit::save::save),
        )
        .route(
            download::DOWNLOAD_PATH,
            axum::routing::get(download::download),
        )
        .route(
            download::batch::BATCH_PATH,
            axum::routing::post(download::batch::issue),
        )
        .route(link::LINK_PATH, axum::routing::post(link::create))
        .route(link::RESOLVE_PATH, axum::routing::post(link::resolve))
        .route(view::TOKEN_PATH, axum::routing::post(view::issue))
        .route(view::RENEW_PATH, axum::routing::post(view::renew))
        .route(view::TEXT_PATH, axum::routing::put(view::put_text))
        .route(view::VIEW_ROOT, axum::routing::get(view::nothing))
        .route(view::VIEW_PREFIX, axum::routing::get(view::nothing))
        .route(view::VIEW_ANY, axum::routing::get(view::view))
        .route(watch::WATCH_PATH, axum::routing::post(watch::watch))
        .route(
            manage::mkdir::MKDIR_PATH,
            axum::routing::post(manage::mkdir::mkdir),
        )
        .route(
            manage::rename::RENAME_PATH,
            axum::routing::post(manage::rename::rename),
        )
        .route(
            trash::delete::DELETE_PATH,
            axum::routing::post(trash::delete::delete),
        )
        .route(trash::api::LIST_PATH, axum::routing::get(trash::api::list))
        .route(
            trash::api::RESTORE_PATH,
            axum::routing::post(trash::api::restore),
        )
        .route(
            trash::api::FOREVER_PATH,
            axum::routing::post(trash::api::delete_forever),
        )
        .route(
            trash::api::EMPTY_PATH,
            axum::routing::post(trash::api::empty),
        )
        .route(upload::PLAN_PATH, axum::routing::post(upload::plan))
        .route(upload::UPLOAD_PATH, axum::routing::put(upload::upload))
        .route(
            jobs::api::JOBS_PATH,
            axum::routing::get(jobs::api::list).post(jobs::api::start),
        )
        .route(
            jobs::api::ANSWER_PATH,
            axum::routing::post(jobs::api::answer),
        )
        .route(
            jobs::api::CANCEL_PATH,
            axum::routing::post(jobs::api::cancel),
        )
        .route(
            jobs::api::DISMISS_PATH,
            axum::routing::post(jobs::api::dismiss),
        )
        .route(
            transfer::PLAN_PATH,
            axum::routing::post(transfer::source::post_plan),
        )
        .route(
            transfer::READ_PATH,
            axum::routing::get(transfer::source::get_read),
        )
        .route(
            transfer::HASH_PATH,
            axum::routing::post(transfer::source::post_hash),
        )
        .route(
            transfer::TRASH_PATH,
            axum::routing::post(transfer::source::post_trash),
        )
        .route(
            transfer::CHECK_PATH,
            axum::routing::post(transfer::target::post_check),
        )
        .route(
            transfer::PART_PATH,
            axum::routing::get(transfer::target::get_part).put(transfer::target::put_part),
        )
        .route(
            transfer::FINISH_PATH,
            axum::routing::post(transfer::target::post_finish),
        )
        .route(
            transfer::FILE_PATH,
            axum::routing::put(transfer::target::put_file),
        )
        .route(
            transfer::DISCARD_PATH,
            axum::routing::post(transfer::target::post_discard),
        )
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// Whether the request may read or change files: a browser's (its cookie), or one another hub
/// forwarded for a browser (the token and exactly one `x-alweice-via: browser`).
pub(crate) fn allow_files(auth: Option<&Auth>, headers: &HeaderMap) -> Result<(), ApiError> {
    match auth {
        Some(Auth::Cookie { .. }) => Ok(()),
        Some(Auth::Bearer) => {
            let mut via = headers.get_all(VIA_HEADER).iter();
            match (via.next(), via.next()) {
                (Some(v), None) if v.as_bytes() == VIA_BROWSER.as_bytes() => Ok(()),
                _ => Err(ApiError::browser_only()),
            }
        }
        None => Err(ApiError::browser_only()),
    }
}

/// Why a file cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileError {
    NotFound,
    /// A folder, or something that is not a regular file (a FIFO, a socket, a device).
    NotAFile,
    Unreadable,
}

impl FileError {
    pub(crate) fn into_api(self) -> ApiError {
        match self {
            FileError::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "FILE_NOT_FOUND",
                "That file does not exist.",
            ),
            FileError::NotAFile => {
                ApiError::new(StatusCode::BAD_REQUEST, "NOT_A_FILE", "That is not a file.")
            }
            FileError::Unreadable => ApiError::new(
                StatusCode::BAD_REQUEST,
                "FILE_UNREADABLE",
                "Cannot read this file.",
            ),
        }
    }
}

/// Opens the regular file at `path` (following links). What it is is read first: opening a
/// FIFO waits for a writer, and a device such as `/dev/zero` never ends.
pub(crate) async fn open_regular(
    path: &Path,
) -> Result<(tokio::fs::File, std::fs::Metadata), FileError> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => FileError::NotFound,
            _ => FileError::Unreadable,
        })?;
    if !meta.is_file() {
        return Err(FileError::NotAFile);
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| FileError::Unreadable)?;
    Ok((file, meta))
}

/// The `Content-Type` of a file, by its extension; `application/octet-stream` when unknown.
pub(crate) fn content_type_for(path: &Path) -> HeaderValue {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    HeaderValue::from_str(mime.essence_str())
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"))
}

/// `raw` as the one spelling of an absolute path (`~` is `home`); an empty or relative one is
/// `400 DIR_NOT_ABSOLUTE`.
pub(crate) fn normalize_path(raw: &str, home: &Path) -> Result<PathBuf, ApiError> {
    hub_platform::normalize_dir(raw, home).map_err(|_| ListError::NotAbsolute.into_api())
}

/// `time` as milliseconds since 1970; 0 when it is unknown or earlier.
pub(crate) fn millis(time: std::io::Result<SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// A query parameter that must be a whole number of at least 0, `default` when left out.
pub(crate) fn count_param(raw: Option<&str>, default: u64) -> Result<u64, ApiError> {
    match raw {
        None => Ok(default),
        Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s
            .parse()
            .map_err(|_| ApiError::bad_request(format!("Not a number: {s}"))),
        Some(s) => Err(ApiError::bad_request(format!("Not a number: {s}"))),
    }
}

#[cfg(test)]
mod tests;
