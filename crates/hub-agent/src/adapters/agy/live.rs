//! A live agy session: one `agy acp` running in the working folder, talked with over ACP
//! (ADR-04-2, ADR-04-4). `session/new` or `session/load` starts it; `session/prompt`,
//! `session/request_permission`, `session/cancel`, `session/set_mode`, `session/set_model` and
//! `session/close` drive it.

use std::collections::VecDeque;
use std::path::Path;

use serde_json::{Value, json};

use super::acp::{AcpClient, AcpMessage, METHOD_NOT_FOUND, MessageOrExit, RpcError};
use super::sessions::{Replay, Updates, check_initialized, initialize_params, spawn_acp};
use crate::AgentEnv;
use crate::session::{
    Answer, Choice, DriverError, LiveSession, Reply, SessionEvent, StartSpec, valid_session_id,
};

#[cfg(test)]
mod tests;

/// A running `agy acp` with one session. See the module documentation.
pub(super) struct AgyLive {
    client: AcpClient,
    session_id: String,
    /// Events read but not handed out yet.
    queue: VecDeque<SessionEvent>,
    /// Lines to write on stdin before reading on (answers to agy's requests). Kept here so a
    /// `next_event` cancelled part way still writes them.
    outbox: VecDeque<Value>,
    /// The mapping of updates to events, carried on from the replay when resumed.
    updates: Updates,
    /// `Exited` has been handed out.
    exited: bool,
}

/// The `Ready` lists of a `session/new` or `session/load` result.
struct Lists {
    models: Vec<Choice>,
    model: Option<String>,
    modes: Vec<Choice>,
    mode: Option<String>,
}

/// The models or modes of a result: `result[key][list]`, each entry's `id_key` and `name`
/// (the id when it has no name), and `result[key][current]`. No such object: none, `None`.
fn choices(
    result: &Value,
    key: &str,
    list: &str,
    id_key: &str,
    current: &str,
) -> (Vec<Choice>, Option<String>) {
    let Some(object) = result.get(key) else {
        return (Vec::new(), None);
    };
    let choices = object
        .get(list)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let id = entry.get(id_key)?.as_str()?;
                    let name = entry.get("name").and_then(Value::as_str).unwrap_or(id);
                    Some(Choice {
                        id: id.to_string(),
                        name: name.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let current = object
        .get(current)
        .and_then(Value::as_str)
        .map(str::to_string);
    (choices, current)
}

impl Lists {
    /// ACP's `modes: {currentModeId, availableModes: [{id, name}]}` and `models:
    /// {currentModelId, availableModels: [{modelId, name}]}`, as agy 1.5.27 gives them.
    fn of(result: &Value) -> Lists {
        let (models, model) = choices(
            result,
            "models",
            "availableModels",
            "modelId",
            "currentModelId",
        );
        let (modes, mode) = choices(result, "modes", "availableModes", "id", "currentModeId");
        Lists {
            models,
            model,
            modes,
            mode,
        }
    }
}

impl AgyLive {
    fn new(client: AcpClient) -> AgyLive {
        AgyLive {
            client,
            session_id: String::new(),
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
            updates: Updates::default(),
            exited: false,
        }
    }

    /// Writes what is waiting in the outbox. A line leaves the outbox only once written, so a
    /// cancelled call writes it again next time rather than never. When stdin is gone the
    /// rest is dropped: the exit is read next.
    async fn flush(&mut self) {
        while let Some(line) = self.outbox.front() {
            if self.client.process().send_line(line).await.is_err() {
                self.outbox.clear();
                return;
            }
            self.outbox.pop_front();
        }
    }

    /// Queues the refusal of a request from agy the Hub does not take (DESIGN-04 I1: never
    /// left unanswered, or agy waits for good).
    fn refuse(&mut self, id: Value) {
        self.outbox.push_back(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": METHOD_NOT_FOUND, "message": "Method not found"},
        }));
    }

    /// Sends a request while starting and waits for its response. Meanwhile requests from agy
    /// are refused with `-32601` at once, and each `session/update` is handed to `on_update`
    /// with its params. The process ending first is `Err(Spawn(<why>))` (K33).
    ///
    /// Not `ShortLived::request`: that reads with `next_message`, which does not see the
    /// process end while something it started holds stdout (K111).
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        on_update: &mut (dyn FnMut(&Value) + Send),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        // When agy cannot be written to, it has exited or is about to: its exit is read below.
        let id = self.client.send_request(method, params).await.ok();
        loop {
            self.flush().await;
            match self.client.next_message_or_exit().await {
                MessageOrExit::Exited(info) => {
                    return Err(DriverError::Spawn(
                        info.reason().unwrap_or_else(|| "exit code 0".to_string()),
                    ));
                }
                MessageOrExit::Message(AcpMessage::Response { id: got, result })
                    if Some(got) == id =>
                {
                    return Ok(result);
                }
                MessageOrExit::Message(AcpMessage::Response { .. }) => {}
                MessageOrExit::Message(AcpMessage::Request { id, .. }) => self.refuse(id),
                MessageOrExit::Message(AcpMessage::Notification { method, params }) => {
                    if method == "session/update" {
                        on_update(&params);
                    }
                }
            }
        }
    }

    /// Takes in one message read while the session runs.
    fn take(&mut self, message: AcpMessage) {
        match message {
            AcpMessage::Response { .. } => {}
            AcpMessage::Request { id, .. } => self.refuse(id),
            AcpMessage::Notification { .. } => {}
        }
    }
}

/// Starts `agy acp` in `spec.cwd` for a new session or to go on with `spec.resume`: see
/// [`crate::session::SessionDriver::start`]. Keeps no timer: the caller bounds the wait.
pub(super) async fn start(
    env: &AgentEnv,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    if let Some(id) = &spec.resume
        && !valid_session_id(id)
    {
        return Err(DriverError::HistoryMissing);
    }
    // The working folder, unlike the short-lived processes: agy works in it.
    let mut live = AgyLive::new(spawn_acp(env, &spec.cwd)?);
    let result = live
        .call("initialize", initialize_params(), &mut |_| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    check_initialized(&result)?;
    let (session_id, result) = match spec.resume {
        None => new_session(&mut live, &spec.cwd).await?,
        Some(id) => {
            let (result, items) = load_session(&mut live, &id, &spec.cwd).await?;
            live.queue.push_back(SessionEvent::History { items });
            (id, result)
        }
    };
    let lists = Lists::of(&result);
    live.session_id = session_id.clone();
    live.queue.push_back(SessionEvent::Ready {
        agent_session_id: session_id,
        models: lists.models,
        model: lists.model,
        modes: lists.modes,
        mode: lists.mode,
    });
    Ok(Box::new(live))
}

/// `session/new`: the new session's id and the result.
async fn new_session(live: &mut AgyLive, cwd: &Path) -> Result<(String, Value), DriverError> {
    let params = json!({"cwd": cwd.to_string_lossy(), "mcpServers": []});
    let result = live
        .call("session/new", params, &mut |_| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    let Some(id) = result.get("sessionId").and_then(Value::as_str) else {
        return Err(DriverError::Protocol(
            "session/new response has no sessionId".to_string(),
        ));
    };
    Ok((id.to_string(), result))
}

/// `session/load`: the result, and the replay of this session folded into items.
async fn load_session(
    live: &mut AgyLive,
    id: &str,
    cwd: &Path,
) -> Result<(Value, Vec<crate::session::Item>), DriverError> {
    let mut replay = Replay::default();
    let params = json!({"sessionId": id, "cwd": cwd.to_string_lossy(), "mcpServers": []});
    let result = live
        .call("session/load", params, &mut |params| {
            if params.get("sessionId").and_then(Value::as_str) == Some(id)
                && let Some(update) = params.get("update")
            {
                replay.push(update);
            }
        })
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    let (items, updates) = replay.into_parts();
    live.updates = updates;
    Ok((result, items))
}

/// What a method not written yet returns.
fn not_yet() -> DriverError {
    DriverError::Protocol("not yet".to_string())
}

#[async_trait::async_trait]
impl LiveSession for AgyLive {
    fn agent_session_id(&self) -> &str {
        &self.session_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            self.flush().await;
            if let Some(event) = self.queue.pop_front() {
                return Some(event);
            }
            if self.exited {
                return None;
            }
            match self.client.next_message_or_exit().await {
                MessageOrExit::Message(message) => self.take(message),
                MessageOrExit::Exited(info) => {
                    self.exited = true;
                    return Some(SessionEvent::Exited {
                        reason: info.reason(),
                    });
                }
            }
        }
    }

    async fn prompt(&mut self, _text: &str) -> Result<(), DriverError> {
        Err(not_yet())
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        Err(not_yet())
    }

    async fn answer(&mut self, _request_id: &str, _answer: Answer) -> Result<(), DriverError> {
        Err(not_yet())
    }

    async fn set_model(&mut self, _model: &str) -> Result<Reply, DriverError> {
        Err(not_yet())
    }

    async fn set_mode(&mut self, _mode: &str) -> Result<Reply, DriverError> {
        Err(not_yet())
    }

    async fn close(&mut self) {}

    fn kill(&mut self) {
        self.client.process().kill();
    }
}
