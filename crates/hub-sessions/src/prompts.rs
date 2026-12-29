//! `GET /api/agents/prompts` and `PUT /api/agents/{id}/prompt`: the file each agent reads its
//! standing instructions from at the start of every conversation (PRD-65), such as
//! `~/.claude/CLAUDE.md`. A write is made only over the content the browser last saw
//! ([`hub_files::write`]).
//!
//! Only for a browser ([`hub_base::auth::allow_browser`]). No route here takes a path: a file is only
//! ever the one its agent's folder and kind come to. What is in one is never logged or cached.

use std::fs::{self, File, Metadata};
use std::future::Future;
use std::io;
use std::path::{Path as FilePath, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Extension, Json, Router};
use futures_util::future::{join_all, try_join_all};
use hub_agent_base::registry::{self, Record};
use hub_agent_base::{AgentError, AgentKind, Kinds, dir_path};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::task::{JoinError, spawn_blocking};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::SessionsState;
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_files::manage::errors::ItemError;
use hub_files::manage::protect::{path_locked, protected};
use hub_files::millis;
use hub_files::write::{self, Ctx, Target, hash, read_at_most};

#[cfg(test)]
mod tests;

pub(crate) const PROMPTS_PATH: &str = "/api/agents/prompts";
pub(crate) const PROMPT_PATH: &str = "/api/agents/{id}/prompt";

/// The most bytes a prompt may hold to be read or written.
const MAX_PROMPT: u64 = 512 * 1024;
const TOO_LARGE: &str = "it is larger than 512 KiB";
const NOT_TEXT: &str = "it is not a text file";
/// How long one agent's files may take: a hung network drive must not keep the others waiting.
/// Below the 10 s the web app waits for this Hub.
const READ_LIMIT: Duration = Duration::from_secs(5);

const READING: &str = "read the agents' prompts";
const SAVING: &str = "save an agent's prompt";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(PROMPTS_PATH, get(read))
        .route(PROMPT_PATH, put(save))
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
    fn of(record: Record, home: &FilePath, kinds: &Kinds) -> Option<Place> {
        let kind = kinds.find(&record.kind)?;
        let file = kind.prompt_file();
        let dir = agent_folder(kind, &record, home);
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

    fn check_folder(&self) -> Result<(), ApiError> {
        if self.folder_missing() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "FOLDER_MISSING",
                "this agent's folder is missing",
            ));
        }
        Ok(())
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

/// The agent's folder, spelled one way.
pub(crate) fn agent_folder(kind: &dyn AgentKind, record: &Record, home: &FilePath) -> PathBuf {
    let dir = dir_path(kind, home, record.dir.as_deref().map(FilePath::new));
    hub_platform::normalize_dir(&dir.to_string_lossy(), home).unwrap_or(dir)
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
async fn places(state: &SessionsState, context: &str) -> Result<Vec<Place>, Response> {
    let home = state.agent_env()?.home;
    let records = state.with_db(context, |c| registry::records(c)).await?;
    Ok(records
        .into_iter()
        .filter_map(|record| Place::of(record, &home, &state.kinds))
        .collect())
}

/// `GET /api/agents/prompts`: `{"prompts": [...]}`, one [`Prompt`] for each agent. A file that
/// cannot be read is told in its own entry and fails nothing else.
async fn read(
    State(state): State<SessionsState>,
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

/// What a `PUT` asks for.
struct Change {
    /// The hash of the content the browser saw; `None` when it saw no file.
    base: Option<String>,
    /// The whole new file; `None` deletes it.
    content: Option<String>,
}

impl Change {
    fn parse(body: Result<Bytes, BytesRejection>) -> Result<Change, ApiError> {
        let mut body = object(body)?;
        let change = Change {
            base: text_or_null(&mut body, "base")?,
            content: text_or_null(&mut body, "content")?,
        };
        match &change.content {
            None if change.base.is_none() => Err(ApiError::bad_request(
                "\"base\" and \"content\" cannot both be null.",
            )),
            Some(text) if text.len() as u64 > MAX_PROMPT => {
                Err(ApiError::new(StatusCode::BAD_REQUEST, "TOO_BIG", TOO_LARGE))
            }
            Some(text) if text.contains('\0') => Err(ApiError::bad_request(NOT_TEXT)),
            _ => Ok(change),
        }
    }

    /// Makes the change; what the file is then. The answer is told from what was written, not
    /// read again: the browser takes its hash as the base of an undo, which must not be made over
    /// what someone else wrote right after.
    fn make(self, ctx: &Ctx, target: &Target) -> Result<Contents, ApiError> {
        let Some(content) = self.content else {
            // `parse` lets no deletion without a base through.
            let base = self.base.unwrap_or_default();
            write::remove(ctx, target, &base).map_err(not_as_seen)?;
            return Ok(Contents::default());
        };
        let saved = write::write(ctx, target, self.base.as_deref(), None, |_| {
            Ok(content.clone().into_bytes())
        })
        .map_err(not_as_seen)?;
        Ok(Contents {
            size: Some(saved.size as u64),
            mtime: Some(saved.mtime),
            hash: Some(saved.hash),
            content: Some(content),
            ..Contents::default()
        })
    }
}

/// The key must be there: leaving it out is not the same as `null`.
pub(crate) fn text_or_null(
    body: &mut Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ApiError> {
    match body.remove(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        _ => Err(ApiError::bad_request(format!(
            "\"{key}\" must be a string or null."
        ))),
    }
}

/// `base` came from a file that could be read, so one that is gone, has grown too big or is no
/// file any more has changed since.
fn not_as_seen(e: ApiError) -> ApiError {
    match e.code {
        "ITEM_GONE" | "TOO_BIG" | "NOT_A_FILE" => write::changed(),
        _ => e,
    }
}

/// `PUT /api/agents/{id}/prompt` with `{"base": "<hash>" | null, "content": "<text>" | null}`:
/// `{"prompt": {...}}`, the agent's [`Prompt`] as this write left it.
async fn save(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let change = allow_browser(auth.as_deref(), &headers).and_then(|()| Change::parse(body));
    let change = match change {
        Ok(change) => change,
        Err(e) => return e.into_response(),
    };
    // A task of its own: when the browser goes away this handler is dropped, while the writing
    // goes on, and the next write of the file must still wait for it.
    let state_there = state.clone();
    match tokio::spawn(async move { save_in_turn(&state_there, &id, change).await }).await {
        Ok(answer) => answer.unwrap_or_else(|refused| refused),
        Err(e) => state.internal(SAVING, e).into_response(),
    }
}

async fn save_in_turn(
    state: &SessionsState,
    id: &str,
    change: Change,
) -> Result<Response, Response> {
    let places = places(state, SAVING).await?;
    let Some(at) = places.iter().position(|place| place.id == id) else {
        let gone = AgentError::NotFound;
        let gone = ApiError::new(StatusCode::NOT_FOUND, gone.code(), gone.to_string());
        return Err(gone.into_response());
    };
    let ctx = Ctx {
        protected: protected(&state.files)
            .await
            .map_err(IntoResponse::into_response)?,
        data_dir: state.config.data_dir.clone(),
        log: state.log.clone(),
        limit: MAX_PROMPT,
    };
    let place = places[at].clone();
    let (place, ctx, target) = blocking(state, move || {
        place.check_folder()?;
        let target = Target::of(&place.path)?;
        match ctx.protected.inside_lock_kind(&target.path) {
            Some(lock) => Err(path_locked(lock)),
            None => Ok((place, ctx, target)),
        }
    })
    .await?;
    let turn = state
        .files
        .files
        .edits
        .turn(hub_platform::dir_key(&target.path))
        .await;
    let contents = blocking(state, move || {
        // Again, after the wait: making the file would make the folder too.
        place.check_folder()?;
        change.make(&ctx, &target)
    })
    .await?;
    drop(turn);

    let looking = places.iter().cloned().enumerate().map(|(i, place)| {
        let looking = spawn_blocking(move || (place.real_file(), i == at && place.overridden()));
        tokio::time::timeout(READ_LIMIT, looking)
    });
    // The write is done: what cannot be told about the files now fails nothing.
    let mut found: Vec<(RealFile, bool)> = join_all(looking)
        .await
        .into_iter()
        .map(|found| found.ok().and_then(Result::ok).unwrap_or_default())
        .collect();
    let keys: Vec<Option<String>> = found.iter().map(|(real, _)| real.key.clone()).collect();
    let (real, overridden) = found.swap_remove(at);
    let looked = Looked {
        contents,
        real,
        overridden,
    };
    let prompt = places[at].prompt(looked, shared_with(&places, &keys, at));
    Ok(Json(json!({ "prompt": prompt })).into_response())
}

async fn blocking<T: Send + 'static>(
    state: &SessionsState,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, Response> {
    spawn_blocking(work)
        .await
        .map_err(|e| state.internal(SAVING, e))
        .and_then(|done| done)
        .map_err(IntoResponse::into_response)
}
