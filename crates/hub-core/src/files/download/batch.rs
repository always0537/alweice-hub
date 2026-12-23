//! Several items downloaded as one zip (I18). The paths are handed over first, in one or more
//! `POST`s, for a code; the browser then downloads with only the code in the address, so the
//! paths stay out of its history and no list is too long for an address.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{Value, json};

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const BATCH_PATH: &str = "/api/files/download/batch";

/// The most paths one code holds.
const MAX_PATHS: usize = 1000;
/// How long a code lives after the last paths were added to it, in seconds.
const LIFETIME: i64 = 60;

/// Who may use a code: the sign-in that asked for it, or, for a request another hub forwarded,
/// any forwarded request (the code only means something on this machine).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    Cookie(String),
    Forwarded,
}

impl Owner {
    /// Of a request [`crate::auth::allow_browser`] let through.
    fn of(auth: Option<&Auth>) -> Owner {
        match auth {
            Some(Auth::Cookie { id_hash }) => Owner::Cookie(id_hash.clone()),
            _ => Owner::Forwarded,
        }
    }
}

struct Batch {
    owner: Owner,
    paths: Vec<PathBuf>,
    /// When paths were last added, in clock seconds.
    touched: i64,
}

impl Batch {
    fn expired(&self, now: i64) -> bool {
        now - self.touched > LIFETIME
    }
}

/// The codes handed out and not used yet. Kept in memory only: a restart forgets them.
#[derive(Default)]
pub(crate) struct Batches(Mutex<HashMap<String, Batch>>);

/// `404 BATCH_GONE`: the web app asks for a new code and tries once more.
fn gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "BATCH_GONE",
        "That download link has expired.",
    )
}

fn too_many() -> ApiError {
    ApiError::bad_request(format!(
        "At most {MAX_PATHS} items can be downloaded at once."
    ))
}

impl Batches {
    /// A new code holding `paths`, or `paths` added to `code`.
    fn add(
        &self,
        code: Option<&str>,
        owner: Owner,
        paths: Vec<PathBuf>,
        now: i64,
    ) -> Result<String, ApiError> {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.retain(|_, b| !b.expired(now));
        let Some(code) = code else {
            if paths.len() > MAX_PATHS {
                return Err(too_many());
            }
            let code = crate::ids::new_hex_id();
            let batch = Batch {
                owner,
                paths,
                touched: now,
            };
            map.insert(code.clone(), batch);
            return Ok(code);
        };
        let batch = map
            .get_mut(code)
            .filter(|b| b.owner == owner)
            .ok_or_else(gone)?;
        if batch.paths.len() + paths.len() > MAX_PATHS {
            return Err(too_many());
        }
        batch.paths.extend(paths);
        batch.touched = now;
        Ok(code.to_string())
    }

    /// The paths of `code`, which is used up by its owner. Another sign-in trying it leaves it
    /// as it is, so it cannot spoil the owner's download.
    fn take(&self, code: &str, owner: &Owner, now: i64) -> Result<Vec<PathBuf>, ApiError> {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(code) {
            Some(b) if b.expired(now) => {
                map.remove(code);
                Err(gone())
            }
            Some(b) if b.owner == *owner => {
                Ok(map.remove(code).map(|b| b.paths).unwrap_or_default())
            }
            _ => Err(gone()),
        }
    }
}

/// The paths for `code`, for `GET /api/files/download?batch=<code>`.
pub(crate) fn take(
    state: &AppState,
    auth: Option<&Auth>,
    code: &str,
) -> Result<Vec<PathBuf>, ApiError> {
    state
        .files
        .batches
        .take(code, &Owner::of(auth), state.config.clock.now())
}

/// `POST /api/files/download/batch` with `{"code"?: <code>, "paths": [<abs>, ...]}`: `200
/// {"code"}`. Whether the paths exist is found out when the zip is made.
pub(crate) async fn issue(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match add(&state, auth.as_deref(), &headers, body) {
        Ok(code) => Json(json!({ "code": code })).into_response(),
        Err(e) => e.into_response(),
    }
}

fn add(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<String, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let body = crate::body::object(body)?;
    let raw: Vec<&str> = body
        .get("paths")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(Value::as_str).collect())
        .ok_or_else(|| ApiError::bad_request("\"paths\" must be a list of paths."))?;
    let code = match body.get("code") {
        None => None,
        Some(Value::String(code)) => Some(code.as_str()),
        Some(_) => return Err(ApiError::bad_request("\"code\" must be a string.")),
    };
    if raw.is_empty() {
        return Err(ApiError::bad_request("Choose at least one item."));
    }
    let Some(home) = state.config.home.as_deref() else {
        return Err(state.internal("download items", hub_platform::NO_HOME_MESSAGE));
    };
    let paths = raw
        .iter()
        .map(|p| crate::files::normalize_path(p, home))
        .collect::<Result<Vec<_>, _>>()?;
    state
        .files
        .batches
        .add(code, Owner::of(auth), paths, state.config.clock.now())
}

#[cfg(test)]
mod tests;
