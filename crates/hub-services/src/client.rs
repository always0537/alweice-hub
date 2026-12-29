//! The MCP client: one connection to each service, and what is asked over it.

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

/// An initialized connection. HTTP keeps none open: it is what later requests have to repeat.
#[derive(Debug, Clone)]
pub(crate) struct Connection {
    /// Tells it from the ones before and after it.
    number: u64,
    /// The [`SignIn::number`](crate::store::SignIn::number) it was made with.
    sign_in: u64,
    version: &'static str,
    session: Option<String>,
}

/// What a request is allowed with.
struct Permit {
    sign_in: u64,
    access: Secret,
    ends_soon: bool,
}

/// What came of one request.
enum Outcome {
    Result(Value),
    TooLarge,
    /// `401`: the sign-in is not good any more.
    SignIn,
    /// `404`: the service forgot the connection, or so it seems; with what it says.
    Expired(String),
    Error(ServiceError),
}

/// Whether a request that may have reached the service may have changed something there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    None,
    Possible,
}

fn unreachable(reason: Reason) -> ServiceError {
    ServiceError::Unreachable(reason)
}

impl Effect {
    /// The error when it is not clear what the service did.
    fn unclear(self, reason: Reason) -> ServiceError {
        match self {
            Effect::None => unreachable(reason),
            Effect::Possible => ServiceError::Unknown,
        }
    }

    fn outcome(self, answer: Result<Answer, Failure>, id: Option<u64>) -> Outcome {
        let answer = match answer {
            Ok(answer) => answer,
            Err(failure) if failure.sent => return Outcome::Error(self.unclear(failure.reason)),
            Err(failure) => return Outcome::Error(unreachable(failure.reason)),
        };
        match answer.status {
            200..=299 => {}
            401 => return Outcome::SignIn,
            404 => return Outcome::Expired(explanation(&answer)),
            400..=499 => return Outcome::Error(ServiceError::Refused(explanation(&answer))),
            // These two say that the same request has to be made elsewhere: nothing was done.
            307 | 308 => return Outcome::Error(unreachable(Reason::Redirect)),
            300..=399 => return Outcome::Error(self.unclear(Reason::Redirect)),
            status => return Outcome::Error(self.unclear(Reason::Status(status))),
        }
        if answer.too_large {
            return Outcome::TooLarge;
        }
        let Some(id) = id else {
            return Outcome::Result(Value::Null);
        };
        match mcp::read(&answer.body, id) {
            Some(Message::Result(result)) => Outcome::Result(result),
            Some(Message::Error(why)) => Outcome::Error(ServiceError::Refused(why)),
            None => Outcome::Error(self.unclear(Reason::Garbled)),
        }
    }
}

impl Services {
    /// Has `service` run `tool` once, within the limit of a call. Dropping this stops only the
    /// waiting.
    pub async fn call(
        &self,
        service: &str,
        tool: &str,
        args: Value,
    ) -> Result<McpResult, ServiceError> {
        let slot = self.slot(service).ok_or(ServiceError::NotConnected)?;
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

    /// Every tool `service` has now, as it describes them.
    pub async fn read_tools(&self, service: &str) -> Result<Vec<Value>, ServiceError> {
        let slot = self.slot(service).ok_or(ServiceError::NotConnected)?;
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
            // It would go on for ever.
            if next == cursor {
                return Err(unreachable(Reason::Garbled));
            }
            cursor = next;
        }
    }

    /// What the service answers to `method`; `None` when that is too large. Asks again only when it
    /// surely did nothing, once for each cause.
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
            // The user may have signed out while the Hub connected.
            self.permit(slot)?;
            let id = slot.next_number();
            let body = mcp::request(id, method, params.clone());
            let request = post(slot, body, &permit, Some(&connection)).answers(id);
            match effect.outcome(request.send(deadline).await, Some(id)) {
                Outcome::Result(result) => return Ok(Some(result)),
                Outcome::TooLarge => return Ok(None),
                Outcome::SignIn => {
                    self.refused_sign_in(slot, &permit.access, &mut renewed, deadline)
                        .await?;
                }
                Outcome::Expired(_) if !reconnected => {
                    reconnected = true;
                    self.disconnected(slot, &connection, deadline).await?;
                }
                Outcome::Expired(why) => return Err(ServiceError::Refused(why)),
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
            ServiceError::Refused(_) => "refused".to_string(),
            other => format!("{other:?}"),
        };
        let id = &slot.service.id;
        self.0.log.info(&format!("service {id}: {step}: {what}"));
    }

    /// The sign-in as it is now, unless the user is signing out.
    fn permit(&self, slot: &Slot) -> Result<Permit, ServiceError> {
        if slot.leaving.load(Ordering::SeqCst) > 0 {
            return Err(ServiceError::NotConnected);
        }
        let sign_in = slot.sign_in().ok_or(ServiceError::NotConnected)?;
        Ok(Permit {
            sign_in: sign_in.number,
            ends_soon: sign_in.ends_soon(self.0.clock.now()),
            access: sign_in.access_token.ok_or(ServiceError::SignInAgain)?,
        })
    }

    /// The connection of this sign-in, made when there is none; `None` when the service refuses the
    /// sign-in.
    async fn connection(
        &self,
        slot: &Slot,
        permit: &Permit,
        deadline: Instant,
    ) -> Result<Option<Connection>, ServiceError> {
        let slow = |_| unreachable(Reason::Timeout);
        // Held while connecting: the others wait for this one.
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

    /// The result of one step of connecting; `None` when the service refuses the sign-in.
    fn connecting(
        &self,
        slot: &Slot,
        step: &str,
        answer: Result<Answer, Failure>,
        id: Option<u64>,
    ) -> Result<Option<Value>, ServiceError> {
        let e = match Effect::None.outcome(answer, id) {
            Outcome::Result(result) => return Ok(Some(result)),
            Outcome::SignIn => return Ok(None),
            Outcome::TooLarge => unreachable(Reason::Garbled),
            Outcome::Expired(why) => ServiceError::Refused(why),
            Outcome::Error(e) => e,
        };
        self.note(slot, step, &e);
        Err(e)
    }

    /// Drops the connection, unless there is a newer one.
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

/// A message to the service, over `connection` once there is one.
fn post(slot: &Slot, body: Vec<u8>, permit: &Permit, connection: Option<&Connection>) -> Request {
    let bearer = format!("Bearer {}", permit.access.0);
    let mut request =
        Request::post(&slot.service.url, "application/json", body).header("Authorization", bearer);
    if let Some(connection) = connection {
        request = request.header("MCP-Protocol-Version", connection.version.to_string());
        if let Some(session) = &connection.session {
            request = request.header("Mcp-Session-Id", session.clone());
        }
    }
    request
}
