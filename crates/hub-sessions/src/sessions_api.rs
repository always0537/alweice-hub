use std::collections::BTreeMap;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use hub_agent_base::session::Answer;
use hub_agent_base::session::command::{self, COMMANDS, Runs};
use hub_live::caller::launch_header;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::SessionsState;
use crate::sessions::{
    Caller, Launch, MAX_GRAPHEMES, SessionError, SessionView, graphemes, normalize,
};
use hub_base::body::{object, string_field};
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;

pub const SESSIONS_PATH: &str = "/api/sessions";
pub const IMPORT_PATH: &str = "/api/sessions/import";
pub const SESSION_PATH: &str = "/api/sessions/{id}";
pub const ITEMS_PATH: &str = "/api/sessions/{id}/items";
pub const CONTEXT_PATH: &str = "/api/sessions/{id}/context";
pub const EXISTING_PATH: &str = "/api/agents/{id}/existing-sessions";
pub const RECENT_FOLDERS_PATH: &str = "/api/agents/{id}/recent-folders";
pub const PROMPTS_PATH: &str = "/api/sessions/{id}/prompts";
pub const INTERRUPT_PATH: &str = "/api/sessions/{id}/interrupt";
pub const SEND_NOW_PATH: &str = "/api/sessions/{id}/send-now";
pub const STOP_TASK_PATH: &str = "/api/sessions/{id}/background/{task_id}/stop";
pub const REQUEST_PATH: &str = "/api/sessions/{id}/requests/{request_id}";
pub const MODEL_PATH: &str = "/api/sessions/{id}/model";
pub const MODE_PATH: &str = "/api/sessions/{id}/mode";
pub const EFFORT_PATH: &str = "/api/sessions/{id}/effort";
pub const END_PATH: &str = "/api/sessions/{id}/end";
pub const RESUME_PATH: &str = "/api/sessions/{id}/resume";
pub const TAKE_OVER_PATH: &str = "/api/sessions/{id}/take-over";
pub const PIN_PATH: &str = "/api/sessions/{id}/pin";
pub const SEEN_PATH: &str = "/api/sessions/{id}/seen";
pub const TITLE_PATH: &str = "/api/sessions/{id}/title";
pub const COMMANDS_PATH: &str = "/api/commands";
pub const SESSION_COMMANDS_PATH: &str = "/api/sessions/{id}/commands";
pub const QUEUE_PATH: &str = "/api/sessions/{id}/queue/{queue_id}";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(SESSIONS_PATH, get(list).post(create))
        // A static segment wins over `{id}`, so this is never taken for a session id.
        .route(IMPORT_PATH, post(import))
        .route(SESSION_PATH, delete(remove))
        .route(ITEMS_PATH, get(items))
        .route(CONTEXT_PATH, get(context))
        .route(EXISTING_PATH, get(existing))
        .route(RECENT_FOLDERS_PATH, get(recent_folders))
        .route(PROMPTS_PATH, post(prompt))
        .route(INTERRUPT_PATH, post(interrupt))
        .route(SEND_NOW_PATH, post(send_now))
        .route(STOP_TASK_PATH, post(stop_task))
        .route(REQUEST_PATH, post(answer))
        .route(MODEL_PATH, put(set_model))
        .route(MODE_PATH, put(set_mode))
        .route(EFFORT_PATH, put(set_effort))
        .route(END_PATH, post(end))
        .route(RESUME_PATH, post(resume))
        .route(TAKE_OVER_PATH, post(take_over))
        .route(PIN_PATH, put(set_pinned))
        .route(SEEN_PATH, post(seen))
        .route(TITLE_PATH, put(rename))
        .route(COMMANDS_PATH, get(list_commands))
        .route(SESSION_COMMANDS_PATH, post(run_command))
        .route(QUEUE_PATH, delete(cancel_queued))
}

pub fn session_error(log: &Log, context: &str, err: SessionError) -> Response {
    match err {
        SessionError::Internal(detail) => internal(log, context, detail).into_response(),
        other => ApiError::new(other.status(), other.code(), other.to_string()).into_response(),
    }
}

pub(crate) async fn may_talk(
    state: &SessionsState,
    id: &str,
    caller: &Caller,
) -> Result<(), Response> {
    state
        .sessions
        .may_talk(id, caller)
        .await
        .map_err(|e| state.session_error("talk to session", e))
}

pub(crate) fn launched(
    status: StatusCode,
    (session, launch): (SessionView, Option<Launch>),
) -> Response {
    let header = launch_header(&session.id, launch);
    (status, header, Json(session)).into_response()
}

#[derive(Deserialize)]
struct CwdQuery {
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct SessionQuery {
    session: Option<String>,
}

async fn list(State(state): State<SessionsState>) -> Response {
    match state.sessions.list().await {
        Ok((sessions, seq)) => Json(json!({
            "sessions": sessions,
            "seq": seq,
            "run": state.sessions.run(),
        }))
        .into_response(),
        Err(e) => state.session_error("list sessions", e),
    }
}

async fn create(
    State(state): State<SessionsState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let agent_id = string_field(&body, "agentId")?.to_string();
        let cwd = string_field(&body, "cwd")?.to_string();
        let text = string_field(&body, "text")?.to_string();
        Ok((agent_id, cwd, text))
    });
    let (agent_id, cwd, text) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    match state
        .sessions
        .create_as(&agent_id, &cwd, &text, caller)
        .await
    {
        Ok(created) => launched(StatusCode::CREATED, created),
        Err(e) => state.session_error("create session", e),
    }
}

async fn items(State(state): State<SessionsState>, Path(id): Path<String>) -> Response {
    match state.sessions.items(&id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) => state.session_error("open session", e),
    }
}

async fn context(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.context_parts(&id).await {
        Ok(context) => Json(json!({ "context": context })).into_response(),
        Err(e) => state.session_error("read context", e),
    }
}

async fn remove(State(state): State<SessionsState>, Path(id): Path<String>) -> Response {
    match state.sessions.delete(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("remove session", e),
    }
}

async fn existing(
    State(state): State<SessionsState>,
    Path(id): Path<String>,
    query: Result<Query<CwdQuery>, QueryRejection>,
    hint: Result<Query<SessionQuery>, QueryRejection>,
) -> Response {
    let cwd = query.ok().and_then(|Query(q)| q.cwd).unwrap_or_default();
    let session = hint.ok().and_then(|Query(q)| q.session);
    match state.sessions.existing(&id, &cwd, session.as_deref()).await {
        Ok(sessions) => Json(json!({ "sessions": sessions })).into_response(),
        Err(e) => state.session_error("existing sessions", e),
    }
}

#[derive(Serialize)]
struct RecentFolder {
    path: String,
    used: i64,
}

async fn recent_folders(State(state): State<SessionsState>, Path(id): Path<String>) -> Response {
    match state.sessions.recent_folders(&id).await {
        Ok(recent) => {
            let folders: Vec<RecentFolder> = recent
                .into_iter()
                .map(|f| RecentFolder {
                    path: f.path,
                    used: f.used,
                })
                .collect();
            Json(json!({ "folders": folders })).into_response()
        }
        Err(e) => state.session_error("recent folders", e),
    }
}

async fn import(
    State(state): State<SessionsState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let agent_id = string_field(&body, "agentId")?.to_string();
        let agent_session_id = string_field(&body, "agentSessionId")?.to_string();
        let cwd = string_field(&body, "cwd")?.to_string();
        let session = body
            .get("session")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok((agent_id, agent_session_id, cwd, session))
    });
    let (agent_id, agent_session_id, cwd, session) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    match state
        .sessions
        .import(&agent_id, &agent_session_id, &cwd, session.as_deref())
        .await
    {
        Ok(session) => (StatusCode::CREATED, Json(session)).into_response(),
        Err(e) => state.session_error("import session", e),
    }
}

fn string_body(body: Result<Bytes, BytesRejection>, key: &str) -> Result<String, ApiError> {
    object(body).and_then(|body| Ok(string_field(&body, key)?.to_string()))
}

fn pictures_of(body: &Map<String, Value>) -> Result<Vec<String>, ApiError> {
    let Some(pictures) = body.get("pictures") else {
        return Ok(Vec::new());
    };
    serde_json::from_value(pictures.clone())
        .map_err(|_| ApiError::bad_request("\"pictures\" must be a list of strings."))
}

async fn prompt(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let text = string_field(&body, "text")?.to_string();
        Ok((text, pictures_of(&body)?))
    });
    let (text, pictures) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.prompt(&id, &text, &pictures).await {
        Ok(queue_id) => {
            (StatusCode::ACCEPTED, Json(json!({ "queueId": queue_id }))).into_response()
        }
        Err(e) => state.session_error("prompt session", e),
    }
}

async fn interrupt(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.interrupt(&id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("interrupt session", e),
    }
}

async fn send_now(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.send_now(&id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("send now", e),
    }
}

async fn stop_task(
    State(state): State<SessionsState>,
    caller: Caller,
    Path((id, task_id)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.stop_task(&id, &task_id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("stop background work", e),
    }
}

enum Given {
    Answer(Answer),
    Reply(String),
}

fn given_of(body: &Map<String, Value>) -> Result<Given, ApiError> {
    if body.contains_key("reply") {
        if body.contains_key("optionId") || body.contains_key("answers") {
            return Err(ApiError::bad_request(
                "\"reply\" can't be sent together with an answer.",
            ));
        }
        return Ok(Given::Reply(string_field(body, "reply")?.to_string()));
    }
    if !body.contains_key("optionId")
        && let Some(answers) = body.get("answers")
    {
        let answers = serde_json::from_value(answers.clone()).map_err(|_| {
            ApiError::bad_request("\"answers\" must be an object of string arrays.")
        })?;
        let own = match body.get("own") {
            None => BTreeMap::new(),
            Some(own) => serde_json::from_value(own.clone())
                .map_err(|_| ApiError::bad_request("\"own\" must be an object of strings."))?,
        };
        return Ok(Given::Answer(Answer::Answers { answers, own }));
    }
    let option_id = string_field(body, "optionId")?.to_string();
    Ok(Given::Answer(Answer::Option { option_id }))
}

async fn answer(
    State(state): State<SessionsState>,
    caller: Caller,
    Path((id, request_id)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let given = match object(body).and_then(|body| given_of(&body)) {
        Ok(given) => given,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    let done = match given {
        Given::Answer(answer) => state.sessions.answer(&id, &request_id, answer).await,
        Given::Reply(text) => state.sessions.reply(&id, &request_id, &text).await,
    };
    match done {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("answer request", e),
    }
}

async fn set_model(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let model = match string_body(body, "model") {
        Ok(model) => model,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.set_model(&id, &model).await {
        Ok(model) => Json(json!({ "model": model })).into_response(),
        Err(e) => state.session_error("switch model", e),
    }
}

async fn set_mode(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let mode = match string_body(body, "mode") {
        Ok(mode) => mode,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.set_mode(&id, &mode).await {
        Ok(mode) => Json(json!({ "mode": mode })).into_response(),
        Err(e) => state.session_error("switch mode", e),
    }
}

async fn set_effort(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let effort = match string_body(body, "effort") {
        Ok(effort) => effort,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.set_effort(&id, &effort).await {
        Ok(effort) => Json(json!({ "effort": effort })).into_response(),
        Err(e) => state.session_error("switch effort", e),
    }
}

async fn end(
    State(state): State<SessionsState>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    match state.sessions.end(&id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("end session", e),
    }
}

async fn resume(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let replaces = object(body).and_then(|body| {
        body.contains_key("replaces")
            .then(|| string_field(&body, "replaces").map(str::to_string))
            .transpose()
    });
    let replaces = match replaces {
        Ok(replaces) => replaces,
        Err(e) => return e.into_response(),
    };
    match state
        .sessions
        .resume_as(&id, replaces.as_deref(), caller)
        .await
    {
        Ok(resumed) => launched(StatusCode::OK, resumed),
        Err(e) => state.session_error("resume session", e),
    }
}

async fn take_over(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    match state.sessions.take_over(&id, caller).await {
        Ok(taken) => launched(StatusCode::OK, taken),
        Err(e) => state.session_error("take session over", e),
    }
}

async fn set_pinned(
    State(state): State<SessionsState>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let pinned = object(body).and_then(|body| {
        body.get("pinned")
            .and_then(Value::as_bool)
            .ok_or_else(|| ApiError::bad_request("\"pinned\" must be true or false."))
    });
    let pinned = match pinned {
        Ok(pinned) => pinned,
        Err(e) => return e.into_response(),
    };
    match state.sessions.set_pinned(&id, pinned).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("pin session", e),
    }
}

pub fn session_name(typed: &str) -> Result<String, ApiError> {
    let name = normalize(typed);
    if name.is_empty() {
        return Err(ApiError::bad_request("The name can't be empty."));
    }
    if graphemes(&name) > MAX_GRAPHEMES {
        return Err(ApiError::bad_request(format!(
            "The name can be at most {MAX_GRAPHEMES} characters."
        )));
    }
    Ok(name)
}

async fn rename(
    State(state): State<SessionsState>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let name = object(body).and_then(|body| session_name(string_field(&body, "title")?));
    let name = match name {
        Ok(name) => name,
        Err(e) => return e.into_response(),
    };
    match state.sessions.rename(&id, &name).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("rename session", e),
    }
}

async fn seen(
    State(state): State<SessionsState>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = object(body) {
        return e.into_response();
    }
    match state.sessions.mark_seen(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("mark session seen", e),
    }
}

async fn list_commands() -> Response {
    let commands: Vec<Value> = COMMANDS
        .iter()
        .map(|spec| {
            json!({
                "name": spec.name,
                "args": spec.args,
                "description": spec.description,
                "label": spec.label,
                "noun": spec.noun,
                "cancellable": spec.cancellable,
                "runs": match spec.runs {
                    Runs::Agent(_) => "agent",
                    Runs::Web => "web",
                },
            })
        })
        .collect();
    Json(json!({ "commands": commands })).into_response()
}

fn args_of(body: &Map<String, Value>) -> Result<Option<String>, ApiError> {
    match body.get("args") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(args)) => {
            let args = args.trim();
            Ok((!args.is_empty()).then(|| args.to_string()))
        }
        Some(_) => Err(ApiError::bad_request("\"args\" must be a string.")),
    }
}

async fn run_command(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let name = string_field(&body, "name")?.to_string();
        let args = args_of(&body)?;
        Ok((name, args))
    });
    let (name, args) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    let Some(Runs::Agent(build)) = command::find(&name).map(|spec| spec.runs) else {
        return state.session_error("run command", SessionError::UnknownCommand);
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.command(&id, build(args)).await {
        Ok(queue_id) => {
            (StatusCode::ACCEPTED, Json(json!({ "queueId": queue_id }))).into_response()
        }
        Err(e) => state.session_error("run command", e),
    }
}

async fn cancel_queued(
    State(state): State<SessionsState>,
    caller: Caller,
    Path((id, queue_id)): Path<(String, String)>,
) -> Response {
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.cancel_queued(&id, &queue_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("cancel queued", e),
    }
}

#[cfg(test)]
mod tests;
