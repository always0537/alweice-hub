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
use hub_base::error::ApiError;
use hub_live::caller::Caller;
use hub_live::tool::ToolOutcome;
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;
use ulid::Ulid;

use super::InboxError;
use crate::MachinesState;
use crate::relays::Relays;

/// Every agent's own limit for a tool must be longer than this.
pub const REQUEST_WAIT: Duration = Duration::from_secs(75);

pub(crate) const REQUESTS_PATH: &str = "/api/hub-requests";

pub(crate) const REQUEST: &str = "hub.request";

struct Open {
    owner: String,
    session: String,
    tool: &'static str,
    args: Value,
    taken: bool,
    answer: oneshot::Sender<Answer>,
}

#[derive(Debug, Clone)]
pub(super) enum Answer {
    Done(ToolOutcome),
    Ask,
    Go,
}

impl Answer {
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

pub(super) enum Unanswered {
    NoRelay,
    NotTaken,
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

struct Waiting<'a>(&'a Requests, Ulid);

impl Waiting<'_> {
    fn leave_the_list(self) -> Option<Open> {
        self.0.lock().remove(&self.1)
    }
}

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
        self.lock().insert(id, open);
        let waiting = Waiting(self, id);
        if self.relays.say(&text) == 0 {
            return Err(Unanswered::NoRelay);
        }
        if let Ok(Ok(answer)) = tokio::time::timeout(self.wait, &mut answer).await {
            return Ok(answer);
        }
        match waiting.leave_the_list() {
            Some(open) if open.taken => Err(Unanswered::Taken),
            Some(_) => Err(Unanswered::NotTaken),
            None => answer.try_recv().map_err(|_| Unanswered::Taken),
        }
    }

    pub(crate) fn open(&self) -> Vec<String> {
        let open = self.lock();
        open.iter().map(|(id, one)| told(*id, &one.owner)).collect()
    }

    fn session_of(&self, id: Ulid) -> Option<String> {
        self.lock().get(&id).map(|one| one.session.clone())
    }

    pub(super) fn take(&self, id: Ulid) -> Option<Value> {
        let mut open = self.lock();
        let one = open.get_mut(&id)?;
        one.taken = true;
        Some(json!({"session": one.session, "tool": one.tool, "args": one.args}))
    }

    fn answer(&self, id: Ulid, answer: Answer) -> bool {
        let mut open = self.lock();
        open.remove(&id)
            .is_some_and(|one| one.answer.send(answer).is_ok())
    }
}

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(&format!("{REQUESTS_PATH}/{{id}}"), get(fetch).post(answer))
}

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

async fn fetch(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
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

async fn answer(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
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
