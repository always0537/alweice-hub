use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use serde_json::{Value, json};

use crate::FilesState;

pub(crate) const BATCH_PATH: &str = "/api/files/download/batch";

const MAX_PATHS: usize = 1000;
const LIFETIME: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    Cookie(String),
    Forwarded,
}

impl Owner {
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
    touched: i64,
}

impl Batch {
    fn expired(&self, now: i64) -> bool {
        now - self.touched > LIFETIME
    }
}

#[derive(Default)]
pub(crate) struct Batches(Mutex<HashMap<String, Batch>>);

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
            let code = hub_base::ids::new_hex_id();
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

pub(crate) fn take(
    state: &FilesState,
    auth: Option<&Auth>,
    code: &str,
) -> Result<Vec<PathBuf>, ApiError> {
    state
        .files
        .batches
        .take(code, &Owner::of(auth), state.config.clock.now())
}

pub(crate) async fn issue(
    State(state): State<FilesState>,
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
    state: &FilesState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<String, ApiError> {
    hub_base::auth::allow_browser(auth, headers)?;
    let body = hub_base::body::object(body)?;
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
        .map(|p| crate::normalize_path(p, home))
        .collect::<Result<Vec<_>, _>>()?;
    state
        .files
        .batches
        .add(code, Owner::of(auth), paths, state.config.clock.now())
}

#[cfg(test)]
mod tests;
