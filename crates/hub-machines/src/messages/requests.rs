//! Asking the Hub that owns a session of this machine to do what its agent called a tool for
//! (PRD-57 I6). This Hub cannot reach the other one, so it says on every relay that there is a
//! request, with only its id and whose it is (`hub.request`); the owner fetches it, does it, and
//! hands the answer in. Kept in memory only.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hub_base::body::{object, string_field};
use hub_base::caller::Caller;
use hub_base::error::ApiError;
use hub_base::tool::ToolOutcome;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;
use ulid::Ulid;

use super::InboxError;
use crate::MachinesState;
use crate::errors;
use crate::relays::Relays;

/// How long an agent waits for the owner's answer: longer than the owner waits for the Hub a
/// message is for ([`super::MAIL_WAIT`]). Every agent's own limit for a tool must be longer still.
pub(crate) const REQUEST_WAIT: Duration = Duration::from_secs(75);

pub(crate) const REQUESTS_PATH: &str = "/api/hub-requests";

/// The `type` of what a relay is told.
pub(crate) const REQUEST: &str = "hub.request";

struct Open {
    /// `owner` in the session's view when it was asked.
    owner: String,
    session: String,
    tool: &'static str,
    args: Value,
    /// The owner fetched it: it may be doing it.
    taken: bool,
    answer: oneshot::Sender<Answer>,
}

/// What the owner answers.
#[derive(Debug, Clone)]
pub(super) enum Answer {
    Done(ToolOutcome),
    /// Nothing was done: the user has to be asked.
    Ask,
    /// It would be done; the answer when only that was asked for.
    Go,
}

impl Answer {
    /// The answer in the body of a request, or the 400 to send.
    fn read(body: &Map<String, Value>) -> Result<Answer, ApiError> {
        let text = string_field(body, "text")?.to_string();
        let says = |key: &str| body.get(key).and_then(Value::as_bool);
        match says("ok") {
            Some(true) => {}
            Some(false) => return Ok(Answer::Done(ToolOutcome::Err(text))),
            None => return Err(ApiError::bad_request("\"ok\" must be true or false.")),
        }
        if let Some(mcp) = body.get("mcp").filter(|mcp| !mcp.is_null()) {
            let read = |mcp: &Value| {
                Some(ToolOutcome::Mcp {
                    content: mcp["content"].as_array()?.clone(),
                    is_error: mcp["isError"].as_bool()?,
                })
            };
            let bad = "\"mcp\" must have the array \"content\", and \"isError\".";
            let outcome = read(mcp).ok_or_else(|| ApiError::bad_request(bad))?;
            return Ok(Answer::Done(outcome));
        }
        Ok(match (says("ask"), says("go")) {
            (Some(true), _) => Answer::Ask,
            (_, Some(true)) => Answer::Go,
            _ => Answer::Done(ToolOutcome::Ok(text)),
        })
    }

    /// As [`Answer::read`] reads it.
    pub(super) fn into_body(self) -> Value {
        match self {
            Answer::Done(ToolOutcome::Ok(text)) => json!({"ok": true, "text": text}),
            Answer::Done(ToolOutcome::Err(text)) => json!({"ok": false, "text": text}),
            Answer::Done(ToolOutcome::Mcp { content, is_error }) => {
                let mcp = json!({"content": content, "isError": is_error});
                json!({"ok": true, "text": "", "mcp": mcp})
            }
            Answer::Ask => json!({"ok": true, "text": "", "ask": true}),
            Answer::Go => json!({"ok": true, "text": "", "go": true}),
        }
    }
}

/// Why there is no answer.
pub(super) enum Unanswered {
    NoRelay,
    NotTaken,
    /// The owner fetched the request, so it may have been done.
    Taken,
}

pub(crate) struct Requests {
    open: Mutex<HashMap<Ulid, Open>>,
    relays: Relays,
    wait: Duration,
}

fn told(id: Ulid, owner: &str) -> String {
    json!({"type": REQUEST, "data": {"id": id.to_string(), "owner": owner}}).to_string()
}

/// Takes the request off when the agent stops waiting for it.
struct Waiting<'a>(&'a Requests, Ulid);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.lock().remove(&self.1);
    }
}

impl Requests {
    pub(super) fn new(relays: Relays, wait: Duration) -> Requests {
        Requests {
            open: Mutex::default(),
            relays,
            wait,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Ulid, Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has `owner` do what the agent of `session` called `tool` for.
    pub(super) async fn ask(
        &self,
        owner: String,
        session: &str,
        tool: &'static str,
        args: Value,
    ) -> Result<Answer, Unanswered> {
        let id = Ulid::new();
        let text = told(id, &owner);
        let (sender, mut answer) = oneshot::channel();
        let open = Open {
            owner,
            session: session.to_string(),
            tool,
            args,
            taken: false,
            answer: sender,
        };
        // Before it is said: a relay that connects right then finds it here.
        self.lock().insert(id, open);
        let _waiting = Waiting(self, id);
        if self.relays.say(&text) == 0 {
            return Err(Unanswered::NoRelay);
        }
        if let Ok(Ok(answer)) = tokio::time::timeout(self.wait, &mut answer).await {
            return Ok(answer);
        }
        // Off the list in the same step as it is looked at: nobody fetches it after it was said not
        // to be done.
        let left = self.lock().remove(&id);
        match left {
            Some(open) if open.taken => Err(Unanswered::Taken),
            Some(_) => Err(Unanswered::NotTaken),
            // Answered at the last moment.
            None => answer.try_recv().map_err(|_| Unanswered::Taken),
        }
    }

    /// What a relay that just connected is told: every request without an answer.
    pub(crate) fn open(&self) -> Vec<String> {
        let open = self.lock();
        open.iter().map(|(id, one)| told(*id, &one.owner)).collect()
    }

    fn session_of(&self, id: Ulid) -> Option<String> {
        self.lock().get(&id).map(|one| one.session.clone())
    }

    fn take(&self, id: Ulid) -> Option<Value> {
        let mut open = self.lock();
        let one = open.get_mut(&id)?;
        one.taken = true;
        Some(json!({"session": one.session, "tool": one.tool, "args": one.args}))
    }

    /// `false` when nobody waits for it any more.
    fn answer(&self, id: Ulid, answer: Answer) -> bool {
        let mut open = self.lock();
        // Sent while the list is held, as `ask` relies on.
        open.remove(&id)
            .is_some_and(|one| one.answer.send(answer).is_ok())
    }
}

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(&format!("{REQUESTS_PATH}/{{id}}"), get(fetch).post(answer))
}

/// The request `id` when it is still open and `caller` shows the launch its session has now.
fn open_for(state: &MachinesState, id: &str, caller: &Caller) -> Result<Ulid, Response> {
    let requests = state.messages.requests();
    let found = Ulid::from_string(id).ok();
    let found = found.and_then(|id| Some((id, requests.session_of(id)?)));
    let Some((id, session)) = found else {
        return Err(ApiError::not_found().into_response());
    };
    let inbox = state.messages.inbox();
    if !inbox.is_ok_and(|inbox| inbox.is_owner(&session, caller)) {
        return Err(InboxError::StartedElsewhere.into_response(&state.log, "hub request"));
    }
    Ok(id)
}

/// `GET /api/hub-requests/{id}`: `{"session","tool","args"}`, for the Hub that owns the session.
/// Only with the token, as every route that says something for a session of another Hub.
async fn fetch(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return errors::token_required().into_response();
    }
    let id = match open_for(&state, &id, &caller) {
        Ok(id) => id,
        Err(refused) => return refused,
    };
    match state.messages.requests().take(id) {
        Some(request) => Json(request).into_response(),
        None => ApiError::not_found().into_response(),
    }
}

/// `POST /api/hub-requests/{id}` with `{"ok": true, "text": "…"}`: the answer for the agent, an
/// error to it when `ok` is false. Instead of the text, `mcp` (`{"content":[…],"isError":false}`) is
/// what a service answered, `ask` that the user has to be asked, and `go` that it would be done.
/// Answered `{}`.
async fn answer(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return errors::token_required().into_response();
    }
    let answer = match object(body).and_then(|body| Answer::read(&body)) {
        Ok(answer) => answer,
        Err(e) => return e.into_response(),
    };
    let id = match open_for(&state, &id, &caller) {
        Ok(id) => id,
        Err(refused) => return refused,
    };
    if state.messages.requests().answer(id, answer) {
        Json(json!({})).into_response()
    } else {
        ApiError::not_found().into_response()
    }
}

#[cfg(test)]
mod tests;
