//! `PUT /api/files/edit`: edits made in the web app, applied in a way that leaves the rest of the
//! file alone (ADR-40-2) and written as [`crate::files::write`] does.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Deserializer};

use super::text::{ApplyError, Change, Eol, apply, convert_to_utf8, create, decode};
use super::{MAX_EDITED, check_encoding};
use crate::auth::{Auth, allow_browser};
use crate::error::ApiError;
use crate::files::manage::protect::{path_locked, protected};
use crate::files::normalize_path;
use crate::files::upload::{check_upload_headers, idle_limited};
use crate::files::view::read_text;
use crate::files::write::{Ctx, Saved, Target, write};
use crate::log::Log;
use crate::server::AppState;

const UTF_8: &str = "utf-8";

#[derive(Debug, Deserialize)]
struct SaveRequest {
    path: String,
    /// The hash of the content `changes` were made to; `null` when the file should be gone, and
    /// is made again.
    #[serde(deserialize_with = "present")]
    base: Option<String>,
    encoding: String,
    eol: Eol,
    changes: Vec<Change>,
    check: Check,
    /// The one change's `insert` is the whole text.
    #[serde(default)]
    full: bool,
    /// Only `utf-8`: the encoding the file is saved in from now on, without a byte order mark.
    convert: Option<String>,
    /// For a file that is made again; one that is there keeps its own.
    bom: Option<bool>,
}

/// `null` is one of the values, so leaving the key out is not the same.
fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(value)
}

/// What the text comes to with the changes in it: how many UTF-16 code units, and their 32-bit
/// FNV-1a, one step for each whole unit. The web app counts the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(super) struct Check {
    pub(super) length: usize,
    pub(super) sum: u32,
}

impl Check {
    pub(super) fn of(text: &str) -> Check {
        let start = Check {
            length: 0,
            sum: 2_166_136_261,
        };
        text.encode_utf16().fold(start, |c, unit| Check {
            length: c.length + 1,
            sum: (c.sum ^ u32::from(unit)).wrapping_mul(16_777_619),
        })
    }
}

impl SaveRequest {
    fn parse(body: &[u8]) -> Result<SaveRequest, ApiError> {
        let request: SaveRequest = serde_json::from_slice(body)
            .map_err(|e| ApiError::bad_request(format!("This is not a save: {e}.")))?;
        check_encoding(&request.encoding)?;
        if request.convert.as_deref().is_some_and(|to| to != UTF_8) {
            return Err(ApiError::bad_request("\"convert\" can only be utf-8."));
        }
        if request.full && request.changes.len() != 1 {
            return Err(ApiError::bad_request(
                "The whole text must be the only change.",
            ));
        }
        if request.base.is_none() {
            if !matches!(request.changes.as_slice(), [c] if (c.from, c.to) == (0, 0)) {
                return Err(ApiError::bad_request(
                    "A new file needs one change, from 0 to 0.",
                ));
            }
            if request.bom.is_none() {
                return Err(ApiError::bad_request("A new file needs \"bom\"."));
            }
        }
        Ok(request)
    }

    /// The bytes of the new content, given the ones the file has now (`None`: a file made again).
    /// Reading them back must give the text the browser shows.
    fn new_content(&self, old: Option<&[u8]>, log: &Log) -> Result<Vec<u8>, ApiError> {
        let (encoding, eol, changes) = (&self.encoding, self.eol, &self.changes);
        let to = self.convert.as_deref();
        // With either of these there is one change (`parse`).
        let whole = |bom: bool| {
            let bom = bom && to.is_none();
            create(&changes[0].insert, to.unwrap_or(encoding), bom, eol)
        };
        let content = match old {
            None => whole(self.bom == Some(true)),
            Some(old) => {
                let now = decode(old, Some(encoding));
                // Its bytes would be lost, or joined with what is put next to them.
                if !now.readable {
                    return Err(ApiError::bad_request(
                        "Part of this file cannot be read in this encoding.",
                    ));
                }
                if self.full {
                    whole(now.bom)
                } else if to.is_some() {
                    convert_to_utf8(old, encoding, eol, changes)
                } else {
                    apply(old, encoding, eol, changes)
                }
            }
        }
        .map_err(cannot_apply)?;
        if Check::of(&decode(&content, Some(to.unwrap_or(encoding))).text) != self.check {
            log.error(&format!(
                "save {}: the result is not what the browser has ({encoding}, {} changes); nothing was written",
                self.path,
                changes.len()
            ));
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "CHECK_FAILED",
                "The result is not what the browser has.",
            ));
        }
        Ok(content)
    }
}

fn cannot_apply(e: ApplyError) -> ApiError {
    match e {
        ApplyError::Unencodable { ch, .. } => ApiError::new(
            StatusCode::BAD_REQUEST,
            "UNENCODABLE",
            "This file's encoding cannot hold a character.",
        )
        .with_detail(ch),
        ApplyError::BadChanges => ApiError::bad_request("The changes do not fit the file."),
        ApplyError::BadEncoding => ApiError::bad_request("This encoding cannot be written."),
    }
}

/// `PUT /api/files/edit`, sent as an upload is, with the JSON of a [`SaveRequest`]:
/// `200 {"hash", "size", "mtime"}` of the file as it is now.
pub(crate) async fn save(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match run(&state, auth.as_deref(), &headers, body).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run(
    state: &Arc<AppState>,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Saved, ApiError> {
    allow_browser(auth, headers)?;
    check_upload_headers(headers)?;
    let data = idle_limited(
        body.into_data_stream(),
        state.config.hooks.upload_idle(),
        None,
    );
    let body = read_text(Box::pin(data), MAX_EDITED as usize).await?;
    // A task of its own: when the browser goes away this handler is dropped, while the writing
    // goes on, and the next save of the file must still wait for it.
    let state_there = state.clone();
    tokio::spawn(async move { save_in_turn(&state_there, body).await })
        .await
        .map_err(|e| state.internal(SAVING, e))?
}

const SAVING: &str = "save a file";

async fn save_in_turn(state: &AppState, body: axum::body::Bytes) -> Result<Saved, ApiError> {
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal(SAVING, hub_platform::NO_HOME_MESSAGE));
    };
    let protected = protected(state).await?;
    let (request, target, protected) = blocking(state, move || {
        let request = SaveRequest::parse(&body)?;
        let target = Target::of(&normalize_path(&request.path, &home)?)?;
        if let Some(lock) = protected.inside_lock_kind(&target.path) {
            return Err(path_locked(lock));
        }
        Ok((request, target, protected))
    })
    .await?;
    let _turn = state
        .files
        .edits
        .turn(hub_platform::dir_key(&target.path))
        .await;
    let ctx = Ctx {
        protected,
        data_dir: state.config.data_dir.clone(),
        log: state.log.clone(),
        limit: MAX_EDITED,
    };
    blocking(state, move || {
        write(&ctx, &target, request.base.as_deref(), |old| {
            request.new_content(old, &ctx.log)
        })
    })
    .await
}

async fn blocking<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| state.internal(SAVING, e))?
}
