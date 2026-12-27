//! `GET /api/agents/prompts`: the file each agent reads its standing instructions from at the
//! start of every conversation (PRD-65), such as `~/.claude/CLAUDE.md`.
//!
//! Only for a browser ([`crate::auth::allow_browser`]). No route here takes a path: a file is only
//! ever the one its agent's folder and kind come to. What is in one is never logged or cached.

use std::fs::{self, File, Metadata};
use std::future::Future;
use std::io;
use std::path::{Path as FilePath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use futures_util::future::try_join_all;
use hub_agent::registry::{self, Record};
use hub_agent::{adapters, dir_path};
use serde::Serialize;
use serde_json::json;
use tokio::task::{JoinError, spawn_blocking};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::{Auth, allow_browser};
use crate::files::manage::errors::ItemError;
use crate::files::millis;
use crate::files::write::{Target, hash, read_at_most};
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub(crate) const PROMPTS_PATH: &str = "/api/agents/prompts";

/// The most bytes a prompt may hold to be read or written.
const MAX_PROMPT: u64 = 512 * 1024;
const TOO_LARGE: &str = "it is larger than 512 KiB";
const NOT_TEXT: &str = "it is not a text file";
/// How long one agent's files may take: a hung network drive must not keep the others waiting.
/// Below the 10 s the web app waits for this Hub.
const READ_LIMIT: Duration = Duration::from_secs(5);

const READING: &str = "read the agents' prompts";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(PROMPTS_PATH, get(read))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// Where an agent's prompt is, told without the file system.
#[derive(Debug, Clone)]
struct Place {
    id: String,
    name: String,
    dir: PathBuf,
    /// Whether the user picked `dir`. The kind's default one may be missing: the CLI makes it.
    picked: bool,
    path: PathBuf,
    instead: Option<PathBuf>,
    max_bytes: Option<u64>,
}

impl Place {
    /// `None` for a kind this version does not know.
    fn of(record: Record, home: &FilePath) -> Option<Place> {
        let kind = adapters::find(&record.kind)?;
        let file = kind.prompt_file();
        let dir = dir_path(kind, home, record.dir.as_deref().map(FilePath::new));
        let dir = hub_platform::normalize_dir(&dir.to_string_lossy(), home).unwrap_or(dir);
        Some(Place {
            id: record.id,
            name: record.name,
            picked: record.dir.is_some(),
            path: dir.join(file.name),
            instead: file.instead.map(|name| dir.join(name)),
            max_bytes: file.max_bytes,
            dir,
        })
    }

    fn folder_missing(&self) -> bool {
        self.picked && !self.dir.is_dir()
    }

    fn real_file(&self) -> RealFile {
        if self.folder_missing() {
            return RealFile::default();
        }
        let Ok(target) = Target::of(&self.path) else {
            return RealFile::default();
        };
        // A resolved path is absolute, so no home folder comes into it.
        let real = target.path.to_string_lossy();
        let real = hub_platform::normalize_dir(&real, FilePath::new("")).unwrap_or(target.path);
        let key = hub_platform::dir_key(&real);
        RealFile {
            link_to: (key != hub_platform::dir_key(&self.path)).then(|| shown(&real)),
            key: Some(key),
        }
    }

    /// Whether the file the CLI reads instead says anything.
    fn overridden(&self) -> bool {
        let Some(path) = &self.instead else {
            return false;
        };
        // Looked at before it is opened: opening a FIFO waits for a writer.
        if !fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
            return false;
        }
        match File::open(path).and_then(|mut file| read_at_most(&mut file, MAX_PROMPT)) {
            Ok(Some(bytes)) => !String::from_utf8_lossy(&bytes).trim().is_empty(),
            // Nobody has that much white space.
            Ok(None) => true,
            Err(_) => false,
        }
    }

    fn look(&self) -> Looked {
        if self.folder_missing() {
            return Looked {
                contents: Contents {
                    state: ReadState::FolderMissing,
                    ..Contents::default()
                },
                ..Looked::default()
            };
        }
        Looked {
            real: self.real_file(),
            contents: Contents::read(&self.path),
            overridden: self.overridden(),
        }
    }

    fn prompt(&self, looked: Looked, shared_with: Vec<String>) -> Prompt {
        Prompt {
            id: self.id.clone(),
            name: self.name.clone(),
            path: shown(&self.path),
            link_to: looked.real.link_to,
            contents: looked.contents,
            max_bytes: self.max_bytes,
            instead: self.instead.as_deref().map(shown),
            overrides: self.instead.is_some().then_some(looked.overridden),
            shared_with,
        }
    }
}

fn shown(path: &FilePath) -> String {
    path.to_string_lossy().into_owned()
}

/// The file a prompt's path leads to, every link followed.
#[derive(Debug, Default)]
struct RealFile {
    /// Its path when that is not the prompt's own.
    link_to: Option<String>,
    /// Equal for two agents that read the same file; `None` when it could not be found.
    key: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ReadState {
    #[default]
    Ok,
    Unreadable,
    FolderMissing,
}

/// The default is what a file that is not there has.
#[derive(Debug, Default, Serialize)]
struct Contents {
    state: ReadState,
    /// The web app shows it after `Couldn't read this file: `.
    error: Option<String>,
    size: Option<u64>,
    mtime: Option<i64>,
    content: Option<String>,
    hash: Option<String>,
}

impl Contents {
    fn unreadable(error: impl Into<String>) -> Contents {
        Contents {
            state: ReadState::Unreadable,
            error: Some(error.into()),
            ..Contents::default()
        }
    }

    fn read(path: &FilePath) -> Contents {
        // Before the content: the web app reads again when a later look at the file differs, so
        // a change in between must not come with the newer time.
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Contents::default(),
            Err(e) => return Contents::unreadable(ItemError::from_io(&e).message),
        };
        let read = match read_text(path, &meta) {
            Ok(text) => Contents {
                hash: Some(hash(text.as_bytes())),
                content: Some(text),
                ..Contents::default()
            },
            Err(error) => Contents::unreadable(error),
        };
        Contents {
            // As `/api/files/stat` gives them: a folder has no size.
            size: (!meta.is_dir()).then_some(meta.len()),
            mtime: Some(millis(meta.modified())),
            ..read
        }
    }
}

/// The text of the file at `path`, every byte of it, or why there is none.
fn read_text(path: &FilePath, meta: &Metadata) -> Result<String, String> {
    // Looked at before it is opened: opening a FIFO waits for a writer.
    if !meta.is_file() {
        return Err("it is not a file".into());
    }
    let bytes = File::open(path)
        .and_then(|mut file| read_at_most(&mut file, MAX_PROMPT))
        .map_err(|e| ItemError::from_io(&e).message)?
        .ok_or(TOO_LARGE)?;
    if bytes.contains(&0) {
        return Err(NOT_TEXT.into());
    }
    String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".into())
}

#[derive(Debug, Default)]
struct Looked {
    contents: Contents,
    real: RealFile,
    overridden: bool,
}

/// One agent's prompt as the API shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Prompt {
    id: String,
    name: String,
    path: String,
    link_to: Option<String>,
    #[serde(flatten)]
    contents: Contents,
    max_bytes: Option<u64>,
    instead: Option<String>,
    overrides: Option<bool>,
    shared_with: Vec<String>,
}

/// What `looking` finds, or an unreadable file when it takes longer than [`READ_LIMIT`]. The
/// blocking thread finishes on its own; only its answer is no longer waited for.
async fn in_time(
    looking: impl Future<Output = Result<Looked, JoinError>>,
) -> Result<Looked, JoinError> {
    tokio::time::timeout(READ_LIMIT, looking)
        .await
        .unwrap_or_else(|_| {
            Ok(Looked {
                contents: Contents::unreadable("reading it took too long"),
                ..Looked::default()
            })
        })
}

/// The ids of the other agents whose file is the one of agent `at`. `keys` has one
/// [`RealFile::key`] for each of `places`.
fn shared_with(places: &[Place], keys: &[Option<String>], at: usize) -> Vec<String> {
    let others = places.iter().zip(keys).enumerate();
    others
        .filter(|(i, (_, key))| *i != at && key.is_some() && **key == keys[at])
        .map(|(_, (place, _))| place.id.clone())
        .collect()
}

/// The registered agents of the kinds this version knows, in the order of `GET /api/agents`.
async fn places(state: &AppState, context: &str) -> Result<Vec<Place>, Response> {
    let home = state.agent_env()?.home;
    let records = state.with_db(context, |c| registry::records(c)).await?;
    Ok(records
        .into_iter()
        .filter_map(|record| Place::of(record, &home))
        .collect())
}

/// `GET /api/agents/prompts`: `{"prompts": [...]}`, one [`Prompt`] for each agent. A file that
/// cannot be read is told in its own entry and fails nothing else.
async fn read(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let places = match places(&state, READING).await {
        Ok(places) => places,
        Err(refused) => return refused,
    };
    let looking = places.iter().cloned().map(|place| {
        // Started here, so all of them run at once.
        in_time(spawn_blocking(move || place.look()))
    });
    let looked = match try_join_all(looking).await {
        Ok(looked) => looked,
        Err(e) => return state.internal(READING, e).into_response(),
    };
    let keys: Vec<Option<String>> = looked.iter().map(|l| l.real.key.clone()).collect();
    let prompts: Vec<Prompt> = places
        .iter()
        .zip(looked)
        .enumerate()
        .map(|(i, (place, looked))| place.prompt(looked, shared_with(&places, &keys, i)))
        .collect();
    Json(json!({ "prompts": prompts })).into_response()
}
