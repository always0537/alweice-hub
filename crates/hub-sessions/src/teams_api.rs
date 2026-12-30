use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use axum::{Json, Router};
use hub_agent_base::session::MailFrom;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::paths::MAX_TEXT;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use ulid::Ulid;

use crate::SessionsState;
use crate::sessions::{Caller, NewWorker, Team, TeamMember};
use crate::sessions_api::{launched, may_talk, session_name};

mod worker;

const WORKERS_PATH: &str = "/api/team-sessions";
const TEAM_PATH: &str = "/api/sessions/{id}/team";
const LEAD_PATH: &str = "/api/sessions/{id}/team/lead";

const LEAD_SHAPE: &str =
    "\"lead\" must have the strings \"session\", \"hub\", \"title\" and \"machine\"";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(WORKERS_PATH, post(start_worker))
        .route(TEAM_PATH, put(set_team))
        .route(LEAD_PATH, put(set_lead))
        .merge(worker::routes())
}

fn fits(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= MAX_TEXT,
        Value::Array(values) => values.iter().all(fits),
        Value::Object(fields) => fields.values().all(fits),
        _ => true,
    }
}

fn with_token(caller: &Caller) -> Result<(), ApiError> {
    match caller {
        Caller::Here => Err(ApiError::token_required()),
        Caller::Elsewhere { .. } => Ok(()),
    }
}

fn body_of(
    caller: &Caller,
    body: Result<Bytes, BytesRejection>,
) -> Result<Map<String, Value>, ApiError> {
    with_token(caller)?;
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

#[derive(Deserialize)]
struct LeadOfWorker {
    #[serde(flatten)]
    member: TeamMember,
    agent: String,
}

#[derive(Deserialize)]
struct Task {
    from: MailFrom,
    text: String,
}

fn optional_text(body: &Map<String, Value>, key: &str) -> Result<Option<String>, ApiError> {
    match body.get(key) {
        None => Ok(None),
        Some(_) => field(body, key, format!("\"{key}\" must be a string or null.")),
    }
}

fn new_worker(body: &Map<String, Value>) -> Result<(Ulid, NewWorker), ApiError> {
    let request = Ulid::from_string(string_field(body, "id")?)
        .map_err(|_| ApiError::bad_request("\"id\" must be a ULID."))?;
    let lead: LeadOfWorker = field(
        body,
        "lead",
        "\"lead\" must have the strings \"session\", \"hub\", \"title\", \"agent\" and \"machine\".",
    )?;
    let task: Task = field(
        body,
        "task",
        "\"task\" must have \"from\", with the strings \"session\", \"title\", \"agent\" and \"machine\", and the string \"text\".",
    )?;
    let title = optional_text(body, "title")?;
    let worker = NewWorker {
        agent_id: string_field(body, "agentId")?.to_string(),
        cwd: string_field(body, "cwd")?.to_string(),
        lead: lead.member,
        lead_agent: lead.agent,
        opened_by: task.from,
        task: task.text,
        title: title.as_deref().map(session_name).transpose()?,
        model: optional_text(body, "model")?,
    };
    Ok((request, worker))
}

async fn start_worker(
    State(state): State<SessionsState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (request, worker) = match body_of(&caller, body).and_then(|body| new_worker(&body)) {
        Ok(asked) => asked,
        Err(e) => return e.into_response(),
    };
    match state.sessions.start_worker(request, worker, caller).await {
        Ok(started) => launched(StatusCode::CREATED, started),
        Err(e) => state.session_error("start worker", e),
    }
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
