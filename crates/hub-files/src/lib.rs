//! Answers are never cached: what is in a file stays out of the browser's HTTP cache.

pub(crate) mod content;
pub mod dirs;
pub mod download;
pub(crate) mod edit;
mod hooks;
pub(crate) mod jobs;
mod link;
pub mod list;
pub mod manage;
mod remote;
#[cfg(test)]
mod rig;
mod roots;
mod rules;
mod stat;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod transfer;
pub mod trash;
pub mod upload;
pub mod view;
pub(crate) mod watch;
pub mod write;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::http::{HeaderValue, StatusCode, header};
use tower_http::set_header::SetResponseHeaderLayer;

use hub_base::error::ApiError;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use list::ListError;

pub use hooks::Hooks;
pub use remote::RemoteFiles;
pub use rules::rules;
pub use state::FilesState;

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 16,
        sql: include_str!("../migrations/0016_trash_roots.sql"),
    },
    Migration {
        number: 17,
        sql: include_str!("../migrations/0017_trash_items.sql"),
    },
    Migration {
        number: 18,
        sql: include_str!("../migrations/0018_transfer_placed.sql"),
    },
    Migration {
        number: 20,
        sql: include_str!("../migrations/0020_file_roots.sql"),
    },
];

pub struct Deps {
    pub remote: Arc<dyn RemoteFiles>,
}

pub async fn assemble(env: &PartEnv, deps: Deps, hooks: Hooks) -> Result<Part<FilesState>, String> {
    let bus = Arc::downgrade(&env.bus);
    let files = Files::new(
        env.log.clone(),
        TrashSetup {
            db: env.db.clone(),
            clock: env.clock.clone(),
            data_dir: env.config.data_dir.clone(),
            home: env.config.home.clone(),
            volumes: Arc::new(trash::RealVolumes),
            publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                if let Some(bus) = bus.upgrade() {
                    bus.publish(kind, None, data);
                }
            }),
        },
    );
    #[cfg(feature = "test-hooks")]
    files.jobs.with_item_delay(hooks.job_item_delay());
    trash::cleanup::at_start(&files.trash).await;
    trash::cleanup::start_cleanup(Arc::downgrade(&files.trash));
    transfer::target::start_cleanup(env.db.clone(), env.clock.clone(), env.log.clone()).await;
    watch::start(
        &files.watch,
        Arc::downgrade(&env.bus),
        env.clock.clone(),
        hooks.watch_sweep(),
        env.closing.clone(),
    );
    let state = FilesState::new(env, deps, hooks, files);
    Ok(Part {
        router: routes().merge(dirs::routes()).with_state(state.clone()),
        state,
        stop: Box::new(|| Box::pin(async {})),
    })
}

pub struct Files {
    link_key: link::LinkKey,
    view_tokens: view::ViewTokens,
    pub(crate) watch: Arc<watch::FileWatch>,
    batches: download::batch::Batches,
    pub(crate) trash: Arc<trash::Trash>,
    pub(crate) jobs: Arc<jobs::Jobs>,
    pub(crate) transfer_parts: Arc<transfer::target::Parts>,
    pub edits: Arc<write::Turns>,
}

pub(crate) struct TrashSetup {
    pub db: hub_base::Db,
    pub clock: Arc<dyn hub_base::clock::Clock>,
    pub data_dir: PathBuf,
    pub home: Option<PathBuf>,
    pub volumes: Arc<dyn trash::Volumes>,
    pub publish: trash::events::Publish,
}

impl Files {
    pub(crate) fn new(log: hub_base::log::Log, setup: TrashSetup) -> Files {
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

fn routes() -> Router<FilesState> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileError {
    NotFound,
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

/// Opening a FIFO waits for a writer, and a device such as `/dev/zero` never ends.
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

pub(crate) fn content_type_for(path: &Path) -> HeaderValue {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    HeaderValue::from_str(mime.essence_str())
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"))
}

pub fn normalize_path(raw: &str, home: &Path) -> Result<PathBuf, ApiError> {
    hub_platform::normalize_dir(raw, home).map_err(|_| ListError::NotAbsolute.into_api())
}

pub fn millis(time: std::io::Result<SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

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
