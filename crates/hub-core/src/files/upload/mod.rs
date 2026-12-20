//! Uploading files (PRD-38): `POST /api/files/upload/plan` (I14) checks the names and conflicts
//! of an upload before anything is sent.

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
use serde_json::{Map, Value, json};

use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::list::ListError;
use crate::files::manage::Os;
use crate::files::manage::conflicts::{self, Incoming};
use crate::files::manage::errors::ItemError;
use crate::files::manage::names;
use crate::files::manage::protect::{Protected, path_locked, protected};
use crate::server::AppState;

pub(crate) const PLAN_PATH: &str = "/api/files/upload/plan";
pub(crate) const UPLOAD_PATH: &str = "/api/files/upload";

/// The most items one plan may hold; the web app sends more in several plans.
pub(crate) const MAX_PLAN_ITEMS: usize = 5000;

/// One item of a plan, by its path under the destination (`/` between parts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanItem {
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub dest: String,
    pub items: Vec<PlanItem>,
}

/// Whether `rel` is a path under the destination: no empty part, `.` or `..`, which could lead
/// out of it.
pub(crate) fn rel_ok(rel: &str) -> bool {
    rel.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `rel` with each part made usable on `os` (decision 25).
pub(crate) fn target(os: Os, rel: &str) -> String {
    rel.split('/')
        .map(|part| names::sanitize(os, part))
        .collect::<Vec<_>>()
        .join("/")
}

/// `{"dest", "items": [{"rel", "kind", "size"}]}`, at most [`MAX_PLAN_ITEMS`] items.
pub(crate) fn parse_plan(body: &Map<String, Value>) -> Result<Plan, ApiError> {
    let dest = crate::body::string_field(body, "dest")?.to_string();
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request("\"items\" must be a list."))?;
    if items.len() > MAX_PLAN_ITEMS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_PLAN_ITEMS} items can be checked at a time."
        )));
    }
    let items = items.iter().map(parse_item).collect::<Result<_, _>>()?;
    Ok(Plan { dest, items })
}

fn parse_item(v: &Value) -> Result<PlanItem, ApiError> {
    let bad = || {
        ApiError::bad_request(
            "Each item needs a path inside the folder, a kind (file or dir) and a size.",
        )
    };
    let rel = v
        .get("rel")
        .and_then(Value::as_str)
        .filter(|rel| rel_ok(rel))
        .ok_or_else(bad)?;
    let is_dir = match v.get("kind").and_then(Value::as_str) {
        Some("file") => false,
        Some("dir") => true,
        _ => return Err(bad()),
    };
    // Not used: only checked, so a client's mistake shows up here.
    v.get("size").and_then(Value::as_u64).ok_or_else(bad)?;
    Ok(PlanItem {
        rel: rel.to_string(),
        is_dir,
    })
}

/// `POST /api/files/upload/plan`: `200 {"items": [{"rel", "target", "renamed"}], "conflicts":
/// [{"rel", "existing", "incoming"}]}`. Creates nothing.
pub(crate) async fn plan(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match run_plan(&state, auth.as_deref(), &headers, body).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run_plan(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Value, ApiError> {
    crate::files::allow_files(auth, headers)?;
    let body = crate::body::object(body)?;
    let plan = parse_plan(&body)?;
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("check an upload", hub_platform::NO_HOME_MESSAGE));
    };
    let dest = crate::files::normalize_path(&plan.dest, &home)?;
    let protected = protected(state).await?;
    tokio::task::spawn_blocking(move || check_plan(&protected, &dest, &plan.items))
        .await
        .map_err(|e| state.internal("check an upload", e))?
}

fn check_plan(protected: &Protected, dest: &Path, items: &[PlanItem]) -> Result<Value, ApiError> {
    match fs::metadata(dest) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(ListError::NotADir.into_api()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ListError::NotFound.into_api()),
        Err(e) => return Err(ItemError::from_io(&e).into_api()),
    }
    if let Some(lock) = protected.inside_lock_kind(dest) {
        return Err(path_locked(lock));
    }
    let os = hub_platform::host_os();
    let incoming: Vec<Incoming> = items
        .iter()
        .map(|item| Incoming {
            rel: target(os, &item.rel),
            is_dir: item.is_dir,
        })
        .collect();
    let answered: Vec<Value> = items
        .iter()
        .zip(&incoming)
        .map(|(item, to)| json!({"rel": item.rel, "target": to.rel, "renamed": to.rel != item.rel}))
        .collect();
    Ok(json!({
        "items": answered,
        "conflicts": conflicts::find(dest, &incoming),
    }))
}

#[cfg(test)]
mod tests;
