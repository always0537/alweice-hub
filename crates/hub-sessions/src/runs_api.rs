use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_base::body::string_field;
use hub_base::error::ApiError;
use hub_live::caller::launch_header;
use serde::Deserialize;
use serde_json::{Map, Value};
use ulid::Ulid;

use crate::SessionsState;
use crate::sessions::{Caller, NewRun, RunSchedule, RunTo};
use crate::sessions_api::session_name;
use crate::teams_api::{body_of, field, with_token};

const RUNS_PATH: &str = "/api/session-runs";
const RUN_PATH: &str = "/api/session-runs/{id}";

const TO_SHAPE: &str = "\"to\" must have either the string \"session\", or the strings \"agentId\" and \"cwd\" and \"model\", a string or null.";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(RUNS_PATH, post(start))
        .route(RUN_PATH, get(status).delete(forget))
}

#[derive(Deserialize)]
struct Schedule {
    id: String,
    name: String,
    machine: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct To {
    session: Option<String>,
    agent_id: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
}

impl To {
    fn read(self) -> Option<RunTo> {
        match self {
            To {
                session: Some(session),
                agent_id: None,
                cwd: None,
                model: None,
            } => Some(RunTo::Session(session)),
            To {
                session: None,
                agent_id: Some(agent_id),
                cwd: Some(cwd),
                model,
            } => Some(RunTo::New {
                agent_id,
                cwd,
                model,
            }),
            _ => None,
        }
    }
}

fn new_run(body: &Map<String, Value>) -> Result<NewRun, ApiError> {
    let id = Ulid::from_string(string_field(body, "id")?)
        .map_err(|_| ApiError::bad_request("\"id\" must be a ULID."))?;
    let schedule: Schedule = field(
        body,
        "schedule",
        "\"schedule\" must have the strings \"id\", \"name\" and \"machine\".",
    )?;
    let to: To = field(body, "to", TO_SHAPE)?;
    Ok(NewRun {
        id,
        schedule: RunSchedule {
            id: schedule.id,
            name: session_name(&schedule.name)?,
            machine: schedule.machine,
        },
        text: string_field(body, "text")?.to_string(),
        to: to.read().ok_or_else(|| ApiError::bad_request(TO_SHAPE))?,
    })
}

async fn start(
    State(state): State<SessionsState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let run = match body_of(&caller, body).and_then(|body| new_run(&body)) {
        Ok(run) => run,
        Err(e) => return e.into_response(),
    };
    let started = state.sessions.start_run(run, caller).await;
    let answer = match started.run {
        Ok(run) => Json(run).into_response(),
        Err(e) => state.session_error("start run", e),
    };
    (launch_header(&started.session, started.launch), answer).into_response()
}

async fn status(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = with_token(&caller) {
        return e.into_response();
    }
    match state.sessions.run_status(&id).await {
        Ok(run) => Json(run).into_response(),
        Err(e) => state.session_error("read run", e),
    }
}

async fn forget(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = with_token(&caller) {
        return e.into_response();
    }
    match state.sessions.forget_run(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("forget run", e),
    }
}

#[cfg(test)]
mod tests;
