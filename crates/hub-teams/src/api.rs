use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::{ApiError, internal};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::acting::Place;
use crate::changes::{Failed, TeamChanges};
use crate::state::TeamsState;

const MOVE_PATH: &str = "/api/teams/move";
const END_PATH: &str = "/api/teams/end";
const REMOVE_PATH: &str = "/api/teams/remove";
const REMOVE_AGENT_PATH: &str = "/api/teams/remove-agent";
const TAKE_OVER_PATH: &str = "/api/teams/take-over";

pub(crate) fn routes() -> Router<TeamsState> {
    Router::new()
        .route(MOVE_PATH, post(move_session))
        .route(END_PATH, post(end_team))
        .route(REMOVE_PATH, post(remove_team))
        .route(REMOVE_AGENT_PATH, post(remove_agent))
        .route(TAKE_OVER_PATH, post(take_over))
}

type Body = Result<Bytes, BytesRejection>;

fn place(body: &Map<String, Value>, key: &str) -> Result<Place, ApiError> {
    let place = body
        .get(key)
        .and_then(|place| Place::deserialize(place).ok());
    place.ok_or_else(|| {
        let shape = format!("\"{key}\" must have the strings \"machine\" and \"id\".");
        ApiError::bad_request(shape)
    })
}

fn place_or_null(body: &Map<String, Value>, key: &str) -> Result<Option<Place>, ApiError> {
    match body.get(key) {
        Some(Value::Null) => Ok(None),
        _ => place(body, key).map(Some),
    }
}

impl TeamsState {
    async fn finish<F, E>(&self, change: impl FnOnce(Arc<TeamChanges>) -> F) -> Response
    where
        F: Future<Output = Result<Vec<Failed>, E>> + Send + 'static,
        E: From<ApiError> + IntoResponse + Send + 'static,
    {
        let changing = tokio::spawn(change(self.changes()));
        let changed = changing.await;
        let changed =
            changed.unwrap_or_else(|e| Err(internal(self.log(), "change a team", e).into()));
        match changed {
            Ok(failed) => Json(json!({ "failed": failed })).into_response(),
            Err(e) => e.into_response(),
        }
    }
}

fn is_true(body: &Map<String, Value>, key: &str) -> Result<bool, ApiError> {
    match body.get(key) {
        None => Ok(false),
        Some(Value::Bool(is_true)) => Ok(*is_true),
        Some(_) => {
            let shape = format!("\"{key}\" must be true or false.");
            Err(ApiError::bad_request(shape))
        }
    }
}

async fn move_session(
    State(state): State<TeamsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let asked = allow_browser(auth.as_deref(), &headers).and_then(|()| {
        let body = object(body)?;
        Ok((place(&body, "session")?, place_or_null(&body, "to")?))
    });
    let (session, to) = match asked {
        Ok(asked) => asked,
        Err(e) => return e.into_response(),
    };
    let change = |changes: Arc<TeamChanges>| async move {
        changes.move_session(&session, to.as_ref()).await
    };
    state.finish(change).await
}

fn lead_from_browser(
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Place, ApiError> {
    allow_browser(auth, headers)?;
    place(&object(body)?, "lead")
}

async fn end_team(
    State(state): State<TeamsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match lead_from_browser(auth.as_deref(), &headers, body) {
        Ok(lead) => {
            let end = |changes: Arc<TeamChanges>| async move { changes.end_team(&lead).await };
            state.finish(end).await
        }
        Err(e) => e.into_response(),
    }
}

async fn remove_team(
    State(state): State<TeamsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    match lead_from_browser(auth.as_deref(), &headers, body) {
        Ok(lead) => {
            let remove =
                |changes: Arc<TeamChanges>| async move { changes.remove_team(&lead).await };
            state.finish(remove).await
        }
        Err(e) => e.into_response(),
    }
}

async fn remove_agent(State(state): State<TeamsState>, body: Body) -> Response {
    let asked = object(body).and_then(|body| {
        let machine = string_field(&body, "machine")?.to_string();
        Ok((machine, string_field(&body, "agent")?.to_string()))
    });
    let (machine, agent) = match asked {
        Ok(asked) => asked,
        Err(e) => return e.into_response(),
    };
    let remove =
        |changes: Arc<TeamChanges>| async move { changes.remove_agent(&machine, &agent).await };
    state.finish(remove).await
}

async fn take_over(
    State(state): State<TeamsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let asked = allow_browser(auth.as_deref(), &headers).and_then(|()| {
        let body = object(body)?;
        Ok((place(&body, "session")?, is_true(&body, "resume")?))
    });
    match asked {
        Ok((session, resumes)) => {
            let take = |changes: Arc<TeamChanges>| async move {
                changes.take_over(&session, resumes).await
            };
            state.finish(take).await
        }
        Err(e) => e.into_response(),
    }
}
