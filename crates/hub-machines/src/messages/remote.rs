use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use hub_base::auth::sha256_hex;
use hub_live::caller::{LAUNCH_HEADER, SERVICES_HEADER};
use hub_live::tool::ToolOutcome;
use serde::Deserialize;
use serde_json::{Value, json};
use ulid::Ulid;

use super::requests::{Answer, REQUEST_WAIT, REQUESTS_PATH};
use super::services::CALL_SERVICE;
use super::{
    DELIVERED, InboxError, MACHINE_OFFLINE, MAIL_WAIT, Mail, Messages, UNKNOWN, not_delivered,
};
use crate::launches::Kind;
use crate::machines::forward::{Launching, NotSent, ask_machine};
use crate::machines::{MachineId, Machines};
use crate::service_tools::ServiceTools;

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

async fn ask_with(
    machines: &Machines,
    machine: &MachineId,
    session: &str,
    method: Method,
    path: &str,
    mut extra: HeaderMap,
    body: Option<Value>,
) -> Result<(StatusCode, Bytes), NotSent> {
    if let Some(launch) = machines
        .launches()
        .get(machine, Kind::Session, session)
        .await
        && let Ok(launch) = HeaderValue::from_str(&launch)
    {
        extra.insert(LAUNCH_HEADER, launch);
    }
    let body = body.map(|body| body.to_string().into());
    ask_machine(machines, machine, method, path, extra, body).await
}

#[derive(Clone)]
pub struct Asker {
    machines: Machines,
    services: Arc<ServiceTools>,
}

pub struct Asking {
    pub session: Option<String>,
    pub launching: Option<Launching>,
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unasked {
    Offline,
    Unknown,
}

impl From<NotSent> for Unasked {
    fn from(why: NotSent) -> Unasked {
        match why {
            NotSent::Unreachable(_) => Unasked::Unknown,
            _ => Unasked::Offline,
        }
    }
}

impl Asker {
    pub(crate) fn new(machines: Machines, services: Arc<ServiceTools>) -> Asker {
        Asker { machines, services }
    }

    pub async fn ask(
        &self,
        machine: &str,
        asking: Asking,
        wait: Duration,
    ) -> Result<(StatusCode, Bytes), Unasked> {
        let (this, machine) = (self.clone(), machine.to_string());
        let asked = tokio::spawn(async move {
            this.ask_to_the_end(&machine, asking, wait + MAIL_WAIT)
                .await
        });
        match tokio::time::timeout(wait, asked).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) | Err(_) => Err(Unasked::Unknown),
        }
    }

    async fn ask_to_the_end(
        &self,
        machine: &MachineId,
        asking: Asking,
        within: Duration,
    ) -> Result<(StatusCode, Bytes), Unasked> {
        let _turn = match asking.launching {
            Some(_) => {
                let session = asking.session.as_deref().unwrap_or_default();
                Some(self.machines.launches().turn(machine, session).await)
            }
            None => None,
        };
        match tokio::time::timeout(within, self.send(machine, asking)).await {
            Ok(answer) => answer.map_err(Unasked::from),
            Err(_) => Err(Unasked::Unknown),
        }
    }

    async fn send(
        &self,
        machine: &MachineId,
        asking: Asking,
    ) -> Result<(StatusCode, Bytes), NotSent> {
        let Asking {
            session,
            launching,
            method,
            path,
            body,
        } = asking;
        let session = session.unwrap_or_default();
        let mut extra = HeaderMap::new();
        if launching == Some(Launching::Start)
            && let Some(number) = self.services.send(&self.machines, machine).await
        {
            extra.insert(SERVICES_HEADER, number);
        }
        ask_with(
            &self.machines,
            machine,
            &session,
            method,
            &path,
            extra,
            body,
        )
        .await
    }
}

pub(super) async fn hand_over(
    asker: Asker,
    machine: MachineId,
    to: &str,
    mail: Mail,
    wait: Duration,
) -> Result<ToolOutcome, InboxError> {
    let to = to.to_string();
    let task = tokio::spawn(async move {
        let asking = Asking {
            path: format!("/api/sessions/{to}/mail"),
            body: Some(
                json!({"id": Ulid::new().to_string(), "from": mail.from, "text": mail.text}),
            ),
            session: Some(to.clone()),
            launching: Some(Launching::Start),
            method: Method::POST,
        };
        let sending = async {
            let _turn = asker.machines.launches().turn(&machine, &to).await;
            asker.send(&machine, asking).await
        };
        match tokio::time::timeout(wait, sending).await {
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

#[derive(Deserialize)]
struct Request {
    session: String,
    tool: String,
    args: Value,
}

impl Messages {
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
        let launches = machines
            .launches()
            .of_machine(&machine, Kind::Session)
            .await;
        let own = launches
            .into_iter()
            .find(|(_, launch)| sha256_hex(launch) == owner);
        let Some((session, _)) = own else {
            return;
        };
        let path = format!("{REQUESTS_PATH}/{id}");
        let within = |asking| tokio::time::timeout(REQUEST_WAIT, asking);
        let fetching = ask(machines, &machine, &session, Method::GET, &path, None);
        let Ok(Ok((StatusCode::OK, body))) = within(fetching).await else {
            return;
        };
        let Ok(request) = serde_json::from_slice::<Request>(&body) else {
            return;
        };
        // Untrusted: the machine has no say about any other session.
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
            Ok(Ok((StatusCode::OK | StatusCode::NOT_FOUND, _))) => {}
            Ok(Ok((status, _))) => self.log.error(&format!(
                "messages: machine {machine} did not take an answer: {status}"
            )),
            Ok(Err(_)) | Err(_) => {}
        }
    }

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

#[cfg(test)]
mod tests;
