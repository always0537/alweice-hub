use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::errors::{Reason, ServiceError};
use crate::http::{Answer, Failure, Request};
use crate::mcp::{self, McpResult, Message};
use crate::oauth::explanation;
use crate::secret::Secret;
use crate::services::{Services, Slot};

#[derive(Debug, Clone)]
pub(crate) struct Connection {
    number: u64,
    sign_in: u64,
    version: &'static str,
    session: Option<String>,
}

struct Permit {
    sign_in: u64,
    access: Secret,
    ends_soon: bool,
    renewable: bool,
}

impl Permit {
    fn bearer(&self) -> String {
        format!("Bearer {}", self.access.0)
    }
}

enum Outcome {
    Result(Value),
    TooLarge,
    SignIn,
    /// `404`: the service forgot the connection, or so it seems; with what it says.
    NotFound(String),
    Error(ServiceError),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    None,
    Possible,
}

fn unreachable(reason: Reason) -> ServiceError {
    ServiceError::Unreachable(reason)
}

fn refused(status: u16, said: String) -> ServiceError {
    let status = Some(status);
    ServiceError::Refused { status, said }
}

impl Effect {
    fn unclear(self, reason: Reason) -> ServiceError {
        match self {
            Effect::None => unreachable(reason),
            Effect::Possible => ServiceError::Unknown,
        }
    }

    fn good_body(self, answer: Result<Answer, Failure>) -> Result<Vec<u8>, Outcome> {
        let answer = match answer {
            Ok(answer) => answer,
            Err(failure) if failure.sent => {
                return Err(Outcome::Error(self.unclear(failure.reason)));
            }
            Err(failure) => return Err(Outcome::Error(unreachable(failure.reason))),
        };
        Err(match answer.status {
            200..=299 if answer.too_large => Outcome::TooLarge,
            200..=299 => return Ok(answer.body),
            401 => Outcome::SignIn,
            404 => Outcome::NotFound(explanation(&answer)),
            status @ 400..=499 => Outcome::Error(refused(status, explanation(&answer))),
            // These two say that the same request has to be made elsewhere: nothing was done.
            307 | 308 => Outcome::Error(unreachable(Reason::Redirect)),
            300..=399 => Outcome::Error(self.unclear(Reason::Redirect)),
            status => Outcome::Error(self.unclear(Reason::Status(status))),
        })
    }

    fn mcp_outcome(self, answer: Result<Answer, Failure>, id: Option<u64>) -> Outcome {
        let body = match self.good_body(answer) {
            Ok(body) => body,
            Err(outcome) => return outcome,
        };
        let Some(id) = id else {
            return Outcome::Result(Value::Null);
        };
        match mcp::read(&body, id) {
            Some(Message::Result(result)) => Outcome::Result(result),
            Some(Message::Error(said)) => {
                let status = None;
                Outcome::Error(ServiceError::Refused { status, said })
            }
            None => Outcome::Error(self.unclear(Reason::Garbled)),
        }
    }

    fn api_outcome(self, answer: Result<Answer, Failure>) -> Outcome {
        let body = match self.good_body(answer) {
            Ok(body) => body,
            Err(outcome) => return outcome,
        };
        if body.trim_ascii().is_empty() {
            return Outcome::Result(Value::Null);
        }
        match serde_json::from_slice(&body) {
            Ok(value) => Outcome::Result(value),
            Err(_) => Outcome::Error(self.unclear(Reason::Garbled)),
        }
    }
}

impl Services {
    pub async fn call(
        &self,
        service: &str,
        tool: &str,
        args: Value,
    ) -> Result<McpResult, ServiceError> {
        let slot = self.first_slot(service).ok_or(ServiceError::NotConnected)?;
        let deadline = Instant::now() + self.0.limits.call;
        self.call_by(&slot, tool, args, deadline).await
    }

    pub(crate) async fn call_by(
        &self,
        slot: &Arc<Slot>,
        tool: &str,
        args: Value,
        deadline: Instant,
    ) -> Result<McpResult, ServiceError> {
        let params = json!({ "name": tool, "arguments": args });
        let effect = Effect::Possible;
        match self
            .request(slot, "tools/call", params, effect, deadline)
            .await?
        {
            Some(result) => McpResult::read(result).ok_or(ServiceError::Unknown),
            None => Ok(McpResult::too_large()),
        }
    }

    pub async fn send(
        &self,
        service: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, ServiceError> {
        let slot = self.first_slot(service).ok_or(ServiceError::NotConnected)?;
        let Some(api) = &slot.service.api else {
            let said = "The Hub knows no API of it.".to_string();
            return Err(ServiceError::Refused { status: None, said });
        };
        let url = format!("{api}{path}");
        let effect = match body {
            Some(_) => Effect::Possible,
            None => Effect::None,
        };
        let deadline = Instant::now() + self.0.limits.call;
        let mut renewed = false;
        loop {
            let permit = self.permit(&slot)?;
            if permit.ends_soon && !renewed {
                renewed = true;
                self.renew(&slot, &permit.access, deadline).await?;
                continue;
            }
            let request = to_api(&url, body.as_ref(), &permit);
            let error = match effect.api_outcome(request.send(deadline).await) {
                Outcome::Result(result) => return Ok(result),
                Outcome::SignIn if permit.renewable && !renewed => {
                    renewed = true;
                    self.renew(&slot, &permit.access, deadline).await?;
                    continue;
                }
                Outcome::SignIn => refused(401, "error 401".to_string()),
                Outcome::NotFound(said) => refused(404, said),
                Outcome::TooLarge => effect.unclear(Reason::Garbled),
                Outcome::Error(e) => e,
            };
            self.note(&slot, "api", &error);
            return Err(error);
        }
    }

    pub async fn read_tools(&self, service: &str) -> Result<Vec<Value>, ServiceError> {
        let slot = self.first_slot(service).ok_or(ServiceError::NotConnected)?;
        let deadline = Instant::now() + self.0.limits.list;
        self.tools_by(&slot, deadline).await
    }

    pub(crate) async fn tools_by(
        &self,
        slot: &Arc<Slot>,
        deadline: Instant,
    ) -> Result<Vec<Value>, ServiceError> {
        let mut tools = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let params = match &cursor {
                Value::Null => json!({}),
                cursor => json!({ "cursor": cursor }),
            };
            let page = self.request(slot, "tools/list", params, Effect::None, deadline);
            let page = page.await?.ok_or(unreachable(Reason::Garbled))?;
            let Value::Array(items) = &page["tools"] else {
                return Err(unreachable(Reason::Garbled));
            };
            tools.extend(
                items
                    .iter()
                    .filter(|tool| tool["name"].is_string())
                    .cloned(),
            );
            let next = page["nextCursor"].clone();
            if next.is_null() {
                return Ok(tools);
            }
            // A service that gives the same cursor again would go on for ever.
            if next == cursor {
                return Err(unreachable(Reason::Garbled));
            }
            cursor = next;
        }
    }

    async fn request(
        &self,
        slot: &Arc<Slot>,
        method: &str,
        params: Value,
        effect: Effect,
        deadline: Instant,
    ) -> Result<Option<Value>, ServiceError> {
        let (mut renewed, mut reconnected) = (false, false);
        loop {
            let permit = self.permit(slot)?;
            if permit.ends_soon && !renewed {
                renewed = true;
                self.renew(slot, &permit.access, deadline).await?;
                continue;
            }
            let connection = match self.connection(slot, &permit, deadline).await? {
                Some(connection) => connection,
                None => {
                    self.refused_sign_in(slot, &permit.access, &mut renewed, deadline)
                        .await?;
                    continue;
                }
            };
            self.permit(slot)?;
            let id = slot.next_number();
            let body = mcp::request(id, method, params.clone());
            let request = post(slot, body, &permit, Some(&connection)).answers(id);
            match effect.mcp_outcome(request.send(deadline).await, Some(id)) {
                Outcome::Result(result) => return Ok(Some(result)),
                Outcome::TooLarge => return Ok(None),
                Outcome::SignIn => {
                    self.refused_sign_in(slot, &permit.access, &mut renewed, deadline)
                        .await?;
                }
                Outcome::NotFound(_) if !reconnected => {
                    reconnected = true;
                    self.disconnected(slot, &connection, deadline).await?;
                }
                Outcome::NotFound(said) => return Err(refused(404, said)),
                Outcome::Error(e) => {
                    self.note(slot, method, &e);
                    return Err(e);
                }
            }
        }
    }

    /// Without what the service says: that is not for the log.
    fn note(&self, slot: &Slot, step: &str, error: &ServiceError) {
        let what = match error {
            ServiceError::Unreachable(reason) => reason.to_string(),
            ServiceError::Refused { .. } => "refused".to_string(),
            other => format!("{other:?}"),
        };
        let id = &slot.service.id;
        self.0.log.info(&format!("service {id}: {step}: {what}"));
    }

    pub fn sign_in_number(&self, service: &str) -> Option<u64> {
        let slot = self.first_slot(service)?;
        self.permit(&slot).ok().map(|permit| permit.sign_in)
    }

    fn permit(&self, slot: &Slot) -> Result<Permit, ServiceError> {
        if slot.leaving.load(Ordering::SeqCst) > 0 {
            return Err(ServiceError::NotConnected);
        }
        let sign_in = slot.sign_in().ok_or(ServiceError::NotConnected)?;
        Ok(Permit {
            sign_in: sign_in.number,
            ends_soon: sign_in.ends_soon(self.0.clock.now()),
            renewable: sign_in.refresh_token.is_some(),
            access: sign_in.access_token.ok_or(ServiceError::SignInAgain)?,
        })
    }

    async fn connection(
        &self,
        slot: &Slot,
        permit: &Permit,
        deadline: Instant,
    ) -> Result<Option<Connection>, ServiceError> {
        let slow = |_| unreachable(Reason::Timeout);
        let mut kept = timeout_at(deadline, slot.connection.lock())
            .await
            .map_err(slow)?;
        if let Some(connection) = kept.as_ref().filter(|c| c.sign_in == permit.sign_in) {
            return Ok(Some(connection.clone()));
        }
        *kept = None;
        let id = slot.next_number();
        let request = post(slot, mcp::initialize(id), permit, None).answers(id);
        let answer = request.send(deadline).await;
        let session = answer.as_ref().ok().and_then(|a| a.session.clone());
        let Some(result) = self.connecting(slot, "initialize", answer, Some(id))? else {
            return Ok(None);
        };
        let Some(version) = mcp::version(&result) else {
            let e = unreachable(Reason::Version);
            self.note(slot, "initialize", &e);
            return Err(e);
        };
        let connection = Connection {
            number: id,
            sign_in: permit.sign_in,
            version,
            session,
        };
        let request = post(slot, mcp::initialized(), permit, Some(&connection));
        let answer = request.send(deadline).await;
        if self
            .connecting(slot, "initialized", answer, None)?
            .is_none()
        {
            return Ok(None);
        }
        *kept = Some(connection.clone());
        Ok(Some(connection))
    }

    fn connecting(
        &self,
        slot: &Slot,
        step: &str,
        answer: Result<Answer, Failure>,
        id: Option<u64>,
    ) -> Result<Option<Value>, ServiceError> {
        let e = match Effect::None.mcp_outcome(answer, id) {
            Outcome::Result(result) => return Ok(Some(result)),
            Outcome::SignIn => return Ok(None),
            Outcome::TooLarge => unreachable(Reason::Garbled),
            Outcome::NotFound(said) => refused(404, said),
            Outcome::Error(e) => e,
        };
        self.note(slot, step, &e);
        Err(e)
    }

    async fn disconnected(
        &self,
        slot: &Slot,
        old: &Connection,
        deadline: Instant,
    ) -> Result<(), ServiceError> {
        let kept = timeout_at(deadline, slot.connection.lock()).await;
        let mut kept = kept.map_err(|_| unreachable(Reason::Timeout))?;
        kept.take_if(|connection| connection.number == old.number);
        Ok(())
    }
}

fn to_api(url: &str, body: Option<&Value>, permit: &Permit) -> Request {
    let request = match body {
        Some(body) => Request::post(url, "application/json", body.to_string().into_bytes()),
        None => Request::get(url),
    };
    request.header("Authorization", permit.bearer())
}

fn post(slot: &Slot, body: Vec<u8>, permit: &Permit, connection: Option<&Connection>) -> Request {
    let mut request = Request::post(&slot.service.url, "application/json", body)
        .header("Authorization", permit.bearer());
    if let Some(connection) = connection {
        request = request.header("MCP-Protocol-Version", connection.version.to_string());
        if let Some(session) = &connection.session {
            request = request.header("Mcp-Session-Id", session.clone());
        }
    }
    request
}

#[cfg(test)]
mod tests;
