//! `/api/sessions*`, `/api/agents/{id}/existing-sessions`, `/api/agents/{id}/recent-folders` and
//! `/api/commands`: thin HTTP wrappers around [`Sessions`](crate::sessions::Sessions) and the
//! Hub's command list. Every route sits behind the sign-in gate. Status codes, error codes and
//! messages all come from [`SessionError`].

use std::convert::Infallible;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use hub_agent::session::command::{self, COMMANDS, Runs};
use hub_agent::session::{Answer, Mail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ulid::Ulid;

use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::messages::MAX_TEXT;
use crate::server::AppState;
use crate::sessions::{
    Caller, LAUNCH_HEADER, Launch, MAX_GRAPHEMES, SessionError, SessionView, graphemes, normalize,
};

pub const SESSIONS_PATH: &str = "/api/sessions";
pub const IMPORT_PATH: &str = "/api/sessions/import";
pub const SESSION_PATH: &str = "/api/sessions/{id}";
pub const ITEMS_PATH: &str = "/api/sessions/{id}/items";
pub const EXISTING_PATH: &str = "/api/agents/{id}/existing-sessions";
pub const RECENT_FOLDERS_PATH: &str = "/api/agents/{id}/recent-folders";
pub const PROMPTS_PATH: &str = "/api/sessions/{id}/prompts";
pub const INTERRUPT_PATH: &str = "/api/sessions/{id}/interrupt";
pub const SEND_NOW_PATH: &str = "/api/sessions/{id}/send-now";
pub const STOP_TASK_PATH: &str = "/api/sessions/{id}/background/{task_id}/stop";
pub const REQUEST_PATH: &str = "/api/sessions/{id}/requests/{request_id}";
pub const MODEL_PATH: &str = "/api/sessions/{id}/model";
pub const MODE_PATH: &str = "/api/sessions/{id}/mode";
pub const END_PATH: &str = "/api/sessions/{id}/end";
pub const RESUME_PATH: &str = "/api/sessions/{id}/resume";
pub const TAKE_OVER_PATH: &str = "/api/sessions/{id}/take-over";
pub const MAIL_PATH: &str = "/api/sessions/{id}/mail";
pub const PIN_PATH: &str = "/api/sessions/{id}/pin";
pub const SEEN_PATH: &str = "/api/sessions/{id}/seen";
pub const TITLE_PATH: &str = "/api/sessions/{id}/title";
pub const COMMANDS_PATH: &str = "/api/commands";
pub const SESSION_COMMANDS_PATH: &str = "/api/sessions/{id}/commands";
pub const QUEUE_PATH: &str = "/api/sessions/{id}/queue/{queue_id}";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(SESSIONS_PATH, get(list).post(create))
        // A static segment wins over `{id}`, so this is never taken for a session id.
        .route(IMPORT_PATH, post(import))
        .route(SESSION_PATH, delete(remove))
        .route(ITEMS_PATH, get(items))
        .route(EXISTING_PATH, get(existing))
        .route(RECENT_FOLDERS_PATH, get(recent_folders))
        .route(PROMPTS_PATH, post(prompt))
        .route(INTERRUPT_PATH, post(interrupt))
        .route(SEND_NOW_PATH, post(send_now))
        .route(STOP_TASK_PATH, post(stop_task))
        .route(REQUEST_PATH, post(answer))
        .route(MODEL_PATH, put(set_model))
        .route(MODE_PATH, put(set_mode))
        .route(END_PATH, post(end))
        .route(RESUME_PATH, post(resume))
        .route(TAKE_OVER_PATH, post(take_over))
        .route(MAIL_PATH, post(mail))
        .route(PIN_PATH, put(set_pinned))
        .route(SEEN_PATH, post(seen))
        .route(TITLE_PATH, put(rename))
        .route(COMMANDS_PATH, get(list_commands))
        .route(SESSION_COMMANDS_PATH, post(run_command))
        .route(QUEUE_PATH, delete(cancel_queued))
}

impl AppState {
    /// The response for a failed session request; an internal error is logged under `context`
    /// and answered with the usual 500.
    pub(crate) fn session_error(&self, context: &str, err: SessionError) -> Response {
        match err {
            SessionError::Internal(detail) => self.internal(context, detail).into_response(),
            other => ApiError::new(other.status(), other.code(), other.to_string()).into_response(),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Caller, Infallible> {
        Ok(match parts.extensions.get::<Auth>() {
            Some(Auth::Cookie { .. }) => Caller::Here,
            Some(Auth::Bearer) | None => Caller::Elsewhere(
                parts
                    .headers
                    .get(LAUNCH_HEADER)
                    .and_then(|v| v.to_str().ok())
                    .map(Launch::from_header),
            ),
        })
    }
}

/// The refusal to send when the session is not the caller's to talk to. Every route that says
/// something to the agent asks this first, after its body was read.
async fn may_talk(state: &AppState, id: &str, caller: &Caller) -> Result<(), Response> {
    state
        .sessions
        .may_talk(id, caller)
        .await
        .map_err(|e| state.session_error("talk to session", e))
}

/// The header that gives the caller the `launch` it got of session `id`.
fn launch_header(id: &str, launch: Option<Launch>) -> Option<[(&'static str, HeaderValue); 1]> {
    launch
        .and_then(|l| HeaderValue::from_str(&format!("{id}:{}", l.as_str())).ok())
        .map(|value| [(LAUNCH_HEADER, value)])
}

/// The answer to a start or a take-over: the session, and the launch the caller got.
fn launched(status: StatusCode, (session, launch): (SessionView, Option<Launch>)) -> Response {
    let header = launch_header(&session.id, launch);
    (status, header, Json(session)).into_response()
}

/// `?cwd=<folder>` of `GET /api/agents/{id}/existing-sessions`.
#[derive(Deserialize)]
struct CwdQuery {
    cwd: Option<String>,
}

/// `&session=<id>` of the same route. Read apart from `cwd`: a `session` that cannot be read (given
/// twice) must not make the folder unreadable too.
#[derive(Deserialize)]
struct SessionQuery {
    session: Option<String>,
}

/// `GET /api/sessions`: running sessions first, then newest change first, with the `seq` of the
/// last event the list includes and this run's id (ADR-04-3).
async fn list(State(state): State<Arc<AppState>>) -> Response {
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

/// `POST /api/sessions` with `{"agentId": "...", "cwd": "...", "text": "..."}`: starts the
/// agent's CLI in `cwd` and sends it `text`. The session is the caller's ([`launched`]).
async fn create(
    State(state): State<Arc<AppState>>,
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

/// `GET /api/sessions/{id}/items`: the conversation, read now from the agent's history.
async fn items(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.sessions.items(&id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) => state.session_error("open session", e),
    }
}

/// `DELETE /api/sessions/{id}`: only takes it off the list; the agent's history is not touched.
async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.sessions.delete(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("remove session", e),
    }
}

/// `GET /api/agents/{id}/existing-sessions?cwd=<folder>&session=<id>`. A query that cannot be
/// read, or has no `cwd`, is asked as the empty folder, which `Sessions` refuses as not absolute.
/// `session` (optional) is a running session to ask first; one that does not fit is ignored.
async fn existing(
    State(state): State<Arc<AppState>>,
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

/// One entry of `GET /api/agents/{id}/recent-folders`.
#[derive(Serialize)]
struct RecentFolder {
    path: String,
    /// Higher is newer, across every agent of this machine.
    used: i64,
}

/// `GET /api/agents/{id}/recent-folders`: the folders the agent last opened a session in, the
/// most recent first.
async fn recent_folders(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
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

/// `POST /api/sessions/import` with `{"agentId": "...", "agentSessionId": "...", "cwd": "...",
/// "session": "..."}`. `session` is as for [`existing`]; one that is not a string counts as none.
async fn import(
    State(state): State<Arc<AppState>>,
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

/// The body as a JSON object and the string at `key`, or the 400 to send.
fn string_body(body: Result<Bytes, BytesRejection>, key: &str) -> Result<String, ApiError> {
    object(body).and_then(|body| Ok(string_field(&body, key)?.to_string()))
}

/// `"pictures"` of a prompt's body: the ids `PUT /api/attachments` gave; none when missing.
fn pictures_of(body: &Map<String, Value>) -> Result<Vec<String>, ApiError> {
    let Some(pictures) = body.get("pictures") else {
        return Ok(Vec::new());
    };
    serde_json::from_value(pictures.clone())
        .map_err(|_| ApiError::bad_request("\"pictures\" must be a list of strings."))
}

/// `POST /api/sessions/{id}/prompts` with `{"text": "...", "pictures": ["<id>"]}` (`pictures` is
/// optional): handed to the agent, answered with its queue id without waiting for the agent to
/// read it.
async fn prompt(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/interrupt` with `{}`: answered once the agent stopped the turn.
async fn interrupt(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/send-now` with `{}`: answered once the agent has read every prompt
/// that was unread, at the latest after 10 seconds.
async fn send_now(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/background/{taskId}/stop` with `{}`: answered once the agent took
/// it; the work leaves the list with a later `session.state` (PRD-20 I3).
async fn stop_task(
    State(state): State<Arc<AppState>>,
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

/// The answer in a body: `{"optionId": "..."}`, or `{"answers": {"<question>": ["<option>"]}}`.
/// Whether it fits the request is for `Sessions::answer` to say.
fn answer_of(body: &Map<String, Value>) -> Result<Answer, ApiError> {
    if !body.contains_key("optionId")
        && let Some(answers) = body.get("answers")
    {
        let answers = serde_json::from_value(answers.clone()).map_err(|_| {
            ApiError::bad_request("\"answers\" must be an object of string arrays.")
        })?;
        return Ok(Answer::Answers { answers });
    }
    let option_id = string_field(body, "optionId")?.to_string();
    Ok(Answer::Option { option_id })
}

/// `POST /api/sessions/{id}/requests/{requestId}` with an answer.
async fn answer(
    State(state): State<Arc<AppState>>,
    caller: Caller,
    Path((id, request_id)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let answer = match object(body).and_then(|body| answer_of(&body)) {
        Ok(answer) => answer,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.answer(&id, &request_id, answer).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("answer request", e),
    }
}

/// `PUT /api/sessions/{id}/model` with `{"model": "..."}`: answered once the agent switched.
async fn set_model(
    State(state): State<Arc<AppState>>,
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

/// `PUT /api/sessions/{id}/mode` with `{"mode": "..."}`: answered once the agent switched.
async fn set_mode(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/end` with `{}`: the CLI is asked to end; answered without waiting
/// for that. An ended session is answered the same.
async fn end(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/resume` with `{"replaces": "<session id>"}`: the CLI is started again
/// on the session, which is the caller's then ([`launched`]); one that runs (or starts) is answered
/// as it is when it is the caller's, else `409 STARTED_ELSEWHERE`. `replaces` (optional) is a
/// session to take off the list once this one runs, if it is still empty; the answer does not wait
/// for that or tell of it (`session.removed` does).
async fn resume(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/sessions/{id}/take-over` with `{}`: a running session is the caller's from now on
/// ([`launched`]), and what it does goes on.
async fn take_over(
    State(state): State<Arc<AppState>>,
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

/// The mail in a body, with its id.
fn mail_of(body: &Map<String, Value>) -> Result<(Ulid, Mail), ApiError> {
    let id = Ulid::from_string(string_field(body, "id")?)
        .map_err(|_| ApiError::bad_request("\"id\" must be a ULID."))?;
    let from = body.get("from").cloned().unwrap_or_default();
    let from = serde_json::from_value(from).map_err(|_| {
        ApiError::bad_request(
            "\"from\" must have the strings \"session\", \"title\", \"agent\" and \"machine\".",
        )
    })?;
    let text = string_field(body, "text")?;
    if text.trim().is_empty() || text.len() > MAX_TEXT {
        return Err(ApiError::bad_request(
            "\"text\" must not be empty, and at most 64 KB.",
        ));
    }
    let text = text.to_string();
    Ok((id, Mail { from, text }))
}

/// `POST /api/sessions/{id}/mail` with `{"id":"<ULID>","from":{"session","title","agent",
/// "machine"},"text":"…"}`: another Hub hands in a mail of a session of its own (PRD-57 I5).
/// Answered `{}` once the agent was given it. An ended session is started first and is the
/// caller's then: the launch is in the answer, also when the agent did not get the mail after
/// all. Only with the token: a page must not make up who sent something. The same `id` again
/// within ten minutes gets the first answer.
async fn mail(
    State(state): State<Arc<AppState>>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
    }
    let (mail_id, mail) = match object(body).and_then(|body| mail_of(&body)) {
        Ok(mail) => mail,
        Err(e) => return e.into_response(),
    };
    let (sessions, to) = (state.sessions.clone(), id.clone());
    let deliver = || async move { sessions.deliver_as(&to, mail, caller).await };
    let delivered = state.received.once(mail_id, deliver).await;
    let (result, launch) = delivered.unwrap_or_else(|| {
        let failed = SessionError::Internal("handing a mail over failed".to_string());
        (Err(failed), None)
    });
    let answer = match result {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => state.session_error("deliver mail", e),
    };
    (launch_header(&id, launch), answer).into_response()
}

/// `PUT /api/sessions/{id}/pin` with `{"pinned": true}` or `{"pinned": false}`: answered with
/// the session as it is now. Pinning a pinned session keeps its time.
async fn set_pinned(
    State(state): State<Arc<AppState>>,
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

/// `PUT /api/sessions/{id}/title` with `{"title":"…"}`: renames the session to the title,
/// normalized (PRD-30 I5). The checks come in this order: the body, the title's type, empty,
/// too long, then whether the session exists.
async fn rename(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let name = object(body).and_then(|body| {
        let name = normalize(string_field(&body, "title")?);
        if name.is_empty() {
            return Err(ApiError::bad_request("The name can't be empty."));
        }
        if graphemes(&name) > MAX_GRAPHEMES {
            return Err(ApiError::bad_request(format!(
                "The name can be at most {MAX_GRAPHEMES} characters."
            )));
        }
        Ok(name)
    });
    let name = match name {
        Ok(name) => name,
        Err(e) => return e.into_response(),
    };
    match state.sessions.rename(&id, &name).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("rename session", e),
    }
}

/// `POST /api/sessions/{id}/seen` with `{}`: the session's result was seen. Answered the same
/// when there was nothing to see.
async fn seen(
    State(state): State<Arc<AppState>>,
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

/// `GET /api/commands`: the Hub's commands, with the fields the web app uses (ADR-21-1).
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

/// `"args"` of a command's body: missing, `null` or only white space is none; else the
/// string trimmed.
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

/// `POST /api/sessions/{id}/commands` with `{"name": "compact", "args": "..."}`: made from the
/// command list and queued behind the running turn, answered with its queue id. A name not in
/// the list, or of a command the web app runs, is a 400 whether the session exists or not.
async fn run_command(
    State(state): State<Arc<AppState>>,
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

/// `DELETE /api/sessions/{id}/queue/{queueId}`: takes a queued command off the queue. The
/// body is not read.
async fn cancel_queued(
    State(state): State<Arc<AppState>>,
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
