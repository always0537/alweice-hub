use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, RawQuery, Request, State};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_live::caller::{Caller, Launch, launch_header};
use serde_json::{Map, Value, json};

use crate::TerminalsState;
use crate::errors::TerminalError;
use crate::socket;
use crate::terminals::{TerminalView, Terminals};

pub(crate) const TERMINALS_PATH: &str = "/api/terminals";
const OPTIONS_PATH: &str = "/api/terminals/options";
const TERMINAL_PATH: &str = "/api/terminals/{id}";
const START_PATH: &str = "/api/terminals/{id}/start";
const TAKE_OVER_PATH: &str = "/api/terminals/{id}/take-over";
const SOCKET_PATH: &str = "/api/terminals/{id}/socket";

const NAME_CHARS: usize = 200;

pub(crate) fn routes() -> Router<TerminalsState> {
    Router::new()
        .route(TERMINALS_PATH, get(list).post(create))
        .route(OPTIONS_PATH, get(options))
        .route(TERMINAL_PATH, patch(change).delete(remove))
        .route(START_PATH, post(start))
        .route(TAKE_OVER_PATH, post(take_over))
        .route(SOCKET_PATH, get(socket::open))
        .route_layer(from_fn(only_browsers))
}

async fn only_browsers(auth: Option<Extension<Auth>>, request: Request, next: Next) -> Response {
    match allow_browser(auth.as_deref(), request.headers()) {
        Ok(()) => next.run(request).await,
        Err(refused) => refused.into_response(),
    }
}

async fn ask<T: Send + 'static>(
    state: &TerminalsState,
    ask: impl FnOnce(&Arc<Terminals>) -> Result<T, TerminalError> + Send + 'static,
) -> Result<T, Response> {
    let terminals = state.terminals.clone();
    tokio::task::spawn_blocking(move || ask(&terminals))
        .await
        .unwrap_or_else(|e| Err(TerminalError::Internal(e.to_string())))
        .map_err(|e| e.answer(state.terminals.log()))
}

fn launched(status: StatusCode, (terminal, launch): (TerminalView, Option<Launch>)) -> Response {
    let header = launch_header(&terminal.id, launch);
    (status, header, Json(terminal)).into_response()
}

async fn list(State(state): State<TerminalsState>) -> Result<Response, Response> {
    let terminals = ask(&state, |terminals| Ok(terminals.views())).await?;
    Ok(Json(json!({ "terminals": terminals })).into_response())
}

async fn options(State(state): State<TerminalsState>) -> Result<Response, Response> {
    let options = ask(&state, |terminals| terminals.options()).await?;
    let shells = options.shells.iter();
    let shells = shells.map(|shell| json!({ "id": shell.id, "name": shell.name }));
    let folders = options.last.folders.iter();
    let folders = folders.map(|folder| json!({ "path": folder.path, "used": folder.used }));
    Ok(Json(json!({
        "shells": shells.collect::<Vec<_>>(),
        "lastShell": options.last.shell,
        "folders": folders.collect::<Vec<_>>(),
    }))
    .into_response())
}

async fn create(
    State(state): State<TerminalsState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    let body = object(body).map_err(IntoResponse::into_response)?;
    let field = |key| string_field(&body, key).map(str::to_string);
    let shell = field("shell").map_err(IntoResponse::into_response)?;
    let cwd = field("cwd").map_err(IntoResponse::into_response)?;
    let created = ask(&state, move |terminals| {
        terminals.create(&shell, &cwd, &caller)
    });
    Ok(launched(StatusCode::CREATED, created.await?))
}

enum Change {
    Name(String),
    Pinned(bool),
}

fn read_change(body: &Map<String, Value>) -> Result<Change, ApiError> {
    let mut fields = body.iter();
    match (fields.next(), fields.next()) {
        (Some((key, _)), None) if key == "name" => {
            let name = string_field(body, "name")?.trim();
            if !(1..=NAME_CHARS).contains(&name.chars().count()) {
                let message = format!("A name must be 1 to {NAME_CHARS} characters.");
                return Err(ApiError::bad_request(message));
            }
            Ok(Change::Name(name.to_string()))
        }
        (Some((key, Value::Bool(pinned))), None) if key == "pinned" => Ok(Change::Pinned(*pinned)),
        _ => Err(ApiError::bad_request(
            "Send either \"name\" or \"pinned\", which must be true or false.",
        )),
    }
}

async fn change(
    State(state): State<TerminalsState>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    let change = object(body).and_then(|body| read_change(&body));
    let change = change.map_err(IntoResponse::into_response)?;
    let changed = ask(&state, move |terminals| match change {
        Change::Name(name) => terminals.rename(&id, &name),
        Change::Pinned(pinned) => terminals.set_pinned(&id, pinned),
    });
    Ok(Json(changed.await?).into_response())
}

async fn start(
    State(state): State<TerminalsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    object(body).map_err(IntoResponse::into_response)?;
    let started = ask(&state, move |terminals| terminals.start(&id, &caller));
    Ok(launched(StatusCode::OK, started.await?))
}

async fn remove(
    State(state): State<TerminalsState>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Response> {
    let force = query.is_some_and(|query| query.split('&').any(|field| field == "force=1"));
    ask(&state, move |terminals| terminals.remove(&id, force)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn take_over(
    State(state): State<TerminalsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    object(body).map_err(IntoResponse::into_response)?;
    let taken = ask(&state, move |terminals| terminals.take_over(&id, &caller));
    Ok(launched(StatusCode::OK, taken.await?))
}

#[cfg(test)]
mod tests;
