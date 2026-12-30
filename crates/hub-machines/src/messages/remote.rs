//! What this Hub asks the Hub of one of its machines about a session of its own there, and what
//! that Hub asks this one for the session's agent (`hub.request`, see [`super::requests`]).

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use hub_base::auth::sha256_hex;
use hub_base::caller::{LAUNCH_HEADER, SERVICES_HEADER};
use hub_base::tool::ToolOutcome;
use serde::Deserialize;
use serde_json::{Value, json};
use ulid::Ulid;

use super::requests::{Answer, REQUEST_WAIT, REQUESTS_PATH};
use super::services::CALL_SERVICE;
use super::{DELIVERED, InboxError, MACHINE_OFFLINE, Mail, Messages, UNKNOWN, not_delivered};
use crate::machines::forward::{NotSent, ask_machine};
use crate::machines::{MachineId, Machines};
use crate::service_tools::ServiceTools;

/// Sends `method` `path` to `machine` with the launch this Hub has now for `session`, if any; the
/// answer, read whole.
async fn ask(
    machines: &Machines,
    machine: &MachineId,
    session: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Bytes), NotSent> {
    let none = HeaderMap::new();
    ask_with(machines, machine, session, method, path, none, body).await
}

/// [`ask`] with the headers `extra` too.
async fn ask_with(
    machines: &Machines,
    machine: &MachineId,
    session: &str,
    method: Method,
    path: &str,
    mut extra: HeaderMap,
    body: Option<Value>,
) -> Result<(StatusCode, Bytes), NotSent> {
    if let Some(launch) = machines.launches().get(machine, session).await
        && let Ok(launch) = HeaderValue::from_str(&launch)
    {
        extra.insert(LAUNCH_HEADER, launch);
    }
    let body = body.map(|body| body.to_string().into());
    ask_machine(machines, machine, method, path, extra, body).await
}

/// Hands `mail` to session `to` on `machine`, after whatever else this Hub starts or takes over
/// there; with the tools of the `services`, as the mail may start the session. `wait` counts from its
/// turn. In its own task: a caller that goes away must not lose the launch of a session that was
/// started for the mail.
pub(super) async fn hand_over(
    machines: Machines,
    services: Arc<ServiceTools>,
    machine: MachineId,
    to: &str,
    mail: Mail,
    wait: Duration,
) -> Result<ToolOutcome, InboxError> {
    let to = to.to_string();
    let task = tokio::spawn(async move {
        let _turn = machines.launches().turn(&machine, &to).await;
        let path = format!("/api/sessions/{to}/mail");
        let body = json!({"id": Ulid::new().to_string(), "from": mail.from, "text": mail.text});
        let asking = async {
            let mut extra = HeaderMap::new();
            if let Some(number) = services.send(&machines, &machine).await {
                extra.insert(SERVICES_HEADER, number);
            }
            let post = Method::POST;
            ask_with(&machines, &machine, &to, post, &path, extra, Some(body)).await
        };
        match tokio::time::timeout(wait, asking).await {
            Ok(answer) => outcome(answer),
            Err(_) => ToolOutcome::Err(UNKNOWN.to_string()),
        }
    });
    task.await.map_err(|e| InboxError::Internal(e.to_string()))
}

fn outcome(answer: Result<(StatusCode, Bytes), NotSent>) -> ToolOutcome {
    match answer {
        Ok((status, _)) if status.is_success() => ToolOutcome::Ok(DELIVERED.to_string()),
        Ok((status, body)) => {
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            match body["error"]["message"].as_str() {
                Some(why) => not_delivered(why),
                None => not_delivered(&format!("the session's machine answered {status}.")),
            }
        }
        Err(NotSent::Unreachable(_)) => ToolOutcome::Err(UNKNOWN.to_string()),
        Err(_) => not_delivered(MACHINE_OFFLINE),
    }
}

/// What `GET /api/hub-requests/{id}` gives.
#[derive(Deserialize)]
struct Request {
    session: String,
    tool: String,
    args: Value,
}

impl Messages {
    /// `machine` said on its relay that it has a request: `data` of `hub.request`. Does it in its own
    /// task when it is for this Hub; the caller goes on reading the machine's events.
    pub(crate) fn requested(self: &Arc<Self>, machine: &str, data: &Value) {
        let id = data["id"]
            .as_str()
            .and_then(|id| Ulid::from_string(id).ok());
        let (Some(id), Some(owner)) = (id, data["owner"].as_str()) else {
            return;
        };
        let (this, machine, owner) = (self.clone(), machine.to_string(), owner.to_string());
        tokio::spawn(async move { this.answer(machine, id, &owner).await });
    }

    async fn answer(self: Arc<Self>, machine: MachineId, id: Ulid, owner: &str) {
        let Some(machines) = self.machines.get() else {
            return;
        };
        let launches = machines.launches().of_machine(&machine).await;
        let own = launches
            .into_iter()
            .find(|(_, launch)| sha256_hex(launch) == owner);
        let Some((session, _)) = own else {
            return;
        };
        let path = format!("{REQUESTS_PATH}/{id}");
        // After this long the other Hub has stopped waiting too.
        let within = |asking| tokio::time::timeout(REQUEST_WAIT, asking);
        // Fetched each time it is asked for, and only what comes of it kept: a fetch that failed
        // must not stand in the way of the next.
        let fetching = ask(machines, &machine, &session, Method::GET, &path, None);
        let Ok(Ok((StatusCode::OK, body))) = within(fetching).await else {
            return;
        };
        let Ok(request) = serde_json::from_slice::<Request>(&body) else {
            return;
        };
        // The launch is for this one session: the machine has no say about any other.
        if request.session != session {
            return;
        }
        let (this, on) = (self.clone(), machine.clone());
        let handle = || async move { this.do_request(&on, request).await };
        let done = self.handled.once((machine.clone(), id), handle).await;
        let Some(done) = done.flatten() else {
            return;
        };
        let body = Some(done.into_body());
        let answering = ask(machines, &machine, &session, Method::POST, &path, body);
        match within(answering).await {
            // Gone: it was answered already, or nobody waits any more.
            Ok(Ok((StatusCode::OK | StatusCode::NOT_FOUND, _))) => {}
            Ok(Ok((status, _))) => self.log.error(&format!(
                "messages: machine {machine} did not take an answer: {status}"
            )),
            // It asks again once its relay is back.
            Ok(Err(_)) | Err(_) => {}
        }
    }

    /// Does what the agent of a session of this Hub's own on `machine` called a tool for; `None` when
    /// there is nothing to answer.
    async fn do_request(&self, machine: &MachineId, request: Request) -> Option<Answer> {
        let Request {
            session,
            tool,
            args,
        } = request;
        if tool == CALL_SERVICE {
            return self.do_service(machine, &session, args).await;
        }
        Some(Answer::Done(self.handle(&session, &tool, &args).await))
    }
}
