use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use axum::{Json, Router};
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_base::paths::MAX_TEXT;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::SessionsState;
use crate::sessions::{Caller, Team, TeamMember};
use crate::sessions_api::may_talk;

const TEAM_PATH: &str = "/api/sessions/{id}/team";
const LEAD_PATH: &str = "/api/sessions/{id}/team/lead";

const LEAD_SHAPE: &str =
    "\"lead\" must have the strings \"session\", \"hub\", \"title\" and \"machine\"";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(TEAM_PATH, put(set_team))
        .route(LEAD_PATH, put(set_lead))
}

fn fits(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= MAX_TEXT,
        Value::Array(values) => values.iter().all(fits),
        Value::Object(fields) => fields.values().all(fits),
        _ => true,
    }
}

fn body_of(
    caller: &Caller,
    body: Result<Bytes, BytesRejection>,
) -> Result<Map<String, Value>, ApiError> {
    if matches!(caller, Caller::Here) {
        return Err(ApiError::token_required());
    }
    let body = object(body)?;
    if !body.values().all(fits) {
        return Err(ApiError::bad_request("A text can be at most 64 KB."));
    }
    Ok(body)
}

fn field<T: DeserializeOwned>(
    body: &Map<String, Value>,
    key: &str,
    shape: impl Into<String>,
) -> Result<T, ApiError> {
    body.get(key)
        .and_then(|value| T::deserialize(value).ok())
        .ok_or_else(|| ApiError::bad_request(shape))
}

async fn set_lead(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let lead: Result<Option<TeamMember>, _> = body_of(&caller, body)
        .and_then(|body| field(&body, "lead", format!("{LEAD_SHAPE}, or be null.")));
    let lead = match lead {
        Ok(lead) => lead,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.set_lead(&id, lead).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("set lead", e),
    }
}

async fn set_team(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = body_of(&caller, body).and_then(|body| {
        let team: Option<Team> = field(
            &body,
            "team",
            "\"team\" must have \"hub\", \"held\" and \"elsewhere\", or be null.",
        )?;
        let was: Option<String> = field(&body, "was", "\"was\" must be a string or null.")?;
        Ok((team, was))
    });
    let (team, was) = match fields {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    match state.sessions.set_team(&id, team, was).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("set team", e),
    }
}
