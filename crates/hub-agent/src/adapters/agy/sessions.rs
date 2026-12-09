//! Reading agy's sessions through short-lived `agy acp` processes: each call starts one, asks
//! what it needs and ends it.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;

use super::Agy;
use super::acp::{AcpClient, AcpMessage, METHOD_NOT_FOUND, RpcError};
use super::rfc3339;
use crate::AgentEnv;
use crate::session::{
    AgentCtx, DriverError, ExistingSession, Folder, Item, LiveSession, SessionDriver, SessionEvent,
    StartSpec, StdioProcess, Transcript, valid_session_id,
};

/// How long a process may take to end once its stdin is closed before it is killed.
const END_WAIT: Duration = Duration::from_secs(3);

/// Finds `agy` on PATH and runs `agy acp` in `dir`: no shell, the one fixed argument.
pub(super) fn spawn_acp(env: &AgentEnv, dir: &Path) -> Result<AcpClient, DriverError> {
    let exe = env.find_cli(&Agy).ok_or(DriverError::CliNotFound)?;
    let mut cmd = Command::new(exe);
    cmd.arg("acp").current_dir(dir);
    let process = StdioProcess::spawn(cmd).map_err(|e| DriverError::Spawn(e.to_string()))?;
    Ok(AcpClient::new(process))
}

/// The parameters of `initialize`. No `fs` or `terminal`: agy reads files and runs commands
/// itself.
pub(super) fn initialize_params() -> Value {
    json!({"protocolVersion": 1, "clientCapabilities": {}})
}

/// Checks the result of `initialize`.
pub(super) fn check_initialized(result: &Value) -> Result<(), DriverError> {
    if result.get("protocolVersion").is_none() {
        return Err(DriverError::Protocol(
            "initialize response has no protocolVersion".to_string(),
        ));
    }
    Ok(())
}

/// A running `agy acp`, initialized. Dropping it kills it and everything it started.
pub(super) struct ShortLived {
    client: AcpClient,
}

impl ShortLived {
    /// Finds `agy` on PATH, runs `agy acp` in the home folder and initializes it.
    ///
    /// The home folder, not the session's working folder: the requests that need a folder
    /// carry it, the working folder may have been deleted, and a process started only to read
    /// records has no business in a project folder.
    pub(super) async fn start(env: &AgentEnv) -> Result<ShortLived, DriverError> {
        let mut agy = ShortLived {
            client: spawn_acp(env, &env.home)?,
        };
        let result = agy
            .request("initialize", initialize_params(), |_, _| {})
            .await?
            .map_err(|e| DriverError::Protocol(e.message))?;
        check_initialized(&result)?;
        Ok(agy)
    }

    /// Sends a request and waits for its response. Meanwhile requests from agy are refused
    /// with `-32601` at once, and notifications are handed to `on_notification`. The process
    /// ending first is `Err(Spawn(<why>))`.
    pub(super) async fn request(
        &mut self,
        method: &str,
        params: Value,
        mut on_notification: impl FnMut(&str, &Value),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        let Ok(id) = self.client.send_request(method, params).await else {
            return Err(self.ended().await);
        };
        loop {
            match self.client.next_message().await {
                None => return Err(self.ended().await),
                Some(AcpMessage::Response { id: got, result }) if got == id => return Ok(result),
                Some(AcpMessage::Response { .. }) => {}
                Some(AcpMessage::Request { id, .. }) => {
                    // Failing to send means the process is ending: its stdout says so next.
                    let _ = self
                        .client
                        .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                        .await;
                }
                Some(AcpMessage::Notification { method, params }) => {
                    on_notification(&method, &params);
                }
            }
        }
    }

    /// Sends a request without waiting for its response.
    async fn send(&mut self, method: &str, params: Value) {
        // Not sent means the process has ended, where `end` takes it anyway.
        let _ = self.client.send_request(method, params).await;
    }

    /// Why the process ended before it answered.
    async fn ended(&mut self) -> DriverError {
        let exit = self.client.process().wait_exit().await;
        DriverError::Spawn(exit.reason().unwrap_or_else(|| "exit code 0".to_string()))
    }

    /// Closes stdin, gives the process 3 seconds to end, then kills it.
    pub(super) async fn end(mut self) {
        let process = self.client.process();
        process.close_stdin();
        if tokio::time::timeout(END_WAIT, process.wait_exit())
            .await
            .is_err()
        {
            process.kill();
        }
    }
}

/// What agy writes as `updatedAt` when it has no time: `0001-01-01T00:00:00Z`.
const NO_TIME: i64 = -62_135_596_800;

/// The entries of `session/list`, as agy gives them.
async fn list(agy: &mut ShortLived) -> Result<Vec<Value>, DriverError> {
    let result = agy
        .request("session/list", json!({}), |_, _| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    match result {
        Value::Object(mut result) => match result.remove("sessions") {
            Some(Value::Array(sessions)) => Ok(sessions),
            _ => Err(DriverError::Protocol(
                "session/list result has no sessions list".to_string(),
            )),
        },
        _ => Err(DriverError::Protocol(
            "session/list result is not an object".to_string(),
        )),
    }
}

/// What a folder is compared by: its normalized spelling's key. agy writes some folders as
/// `/C:/Users/...`; the `/` before the drive letter is dropped first. `None` when it is not an
/// absolute path.
fn dir_key_of(raw: &str, home: &Path) -> Option<String> {
    let b = raw.as_bytes();
    let raw = if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        &raw[1..]
    } else {
        raw
    };
    hub_platform::normalize_dir(raw, home)
        .ok()
        .map(|normalized| hub_platform::dir_key(&normalized))
}

/// An entry's title: empty when it has none.
fn title_of(entry: &Value) -> String {
    entry
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// An entry's last change in unix seconds: `None` when missing, not RFC 3339, or agy's
/// "no time".
fn updated_at_of(entry: &Value) -> Option<i64> {
    entry
        .get("updatedAt")
        .and_then(Value::as_str)
        .and_then(rfc3339::parse)
        .filter(|&secs| secs != NO_TIME)
}

/// The sessions agy lists for exactly `cwd` (normalized; sub-folders are other folders), in
/// the order agy gives them. agy leaves sub-conversations out of the list itself.
pub(super) async fn list_existing(
    env: &AgentEnv,
    cwd: &Path,
) -> Result<Vec<ExistingSession>, DriverError> {
    let mut agy = ShortLived::start(env).await?;
    let listed = list(&mut agy).await;
    agy.end().await;
    let wanted =
        dir_key_of(&cwd.to_string_lossy(), &env.home).unwrap_or_else(|| hub_platform::dir_key(cwd));
    Ok(listed?
        .iter()
        .filter(|entry| {
            entry
                .get("cwd")
                .and_then(Value::as_str)
                .and_then(|raw| dir_key_of(raw, &env.home))
                .is_some_and(|key| key == wanted)
        })
        .filter_map(|entry| {
            Some(ExistingSession {
                agent_session_id: entry.get("sessionId")?.as_str()?.to_string(),
                title: title_of(entry),
                updated_at: updated_at_of(entry),
            })
        })
        .collect())
}

/// A conversation as `session/load` replays it, folded into items. Of the updates, user and
/// agent message text and tool calls with their results are kept; the rest (thoughts, plans,
/// commands, modes, content other than text) is skipped.
#[derive(Default)]
pub(super) struct Replay {
    folder: Folder,
    /// The user message being joined from consecutive `user_message_chunk`s.
    user: Option<String>,
    updates: Updates,
}

impl Replay {
    pub(super) fn push(&mut self, update: &Value) {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "user_message_chunk" {
            if let Some(text) = text_of(update) {
                self.user.get_or_insert_default().push_str(text);
            }
        } else {
            self.end_user();
        }
        for event in self.updates.events(update) {
            self.folder.push_event(&event);
        }
    }

    fn end_user(&mut self) {
        if let Some(text) = self.user.take() {
            self.folder.push_user(&text, true);
        }
    }

    fn items(self) -> Vec<Item> {
        self.into_parts().0
    }

    /// The items, and the update mapping to go on with (so a live session that goes on after
    /// the replay keeps counting its `m<n>` ids).
    pub(super) fn into_parts(mut self) -> (Vec<Item>, Updates) {
        self.end_user();
        (self.folder.items(), self.updates)
    }
}

/// The events of agy's `session/update`s that a replay and a live session share (DESIGN-04
/// K19, K53): agent message text, and tool calls with their results. Every other kind of update
/// makes none here; the caller handles what it needs of them.
#[derive(Default)]
pub(super) struct Updates {
    /// The id of agent message chunks that come without one, until another kind of update.
    message_id: Option<String>,
    /// How many such ids have been made (`m1`, `m2`, ...).
    made: u64,
}

impl Updates {
    /// The events `update` makes:
    /// - `agent_message_chunk` with text: `text`, with the chunk's `messageId`, or else `m<n>`,
    ///   the same for consecutive chunks and a new one after any other kind of update;
    /// - `tool_call`: `tool_call` (its `title`, empty when it has none), then `tool_result`
    ///   when it carries a final `status` itself;
    /// - `tool_call_update` with a final `status` (`completed` or `failed`): `tool_result`.
    pub(super) fn events(&mut self, update: &Value) -> Vec<SessionEvent> {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind != "agent_message_chunk" {
            self.end_message();
        }
        let mut events = Vec::new();
        match kind {
            "agent_message_chunk" => {
                if let Some(delta) = text_of(update) {
                    let message_id = match update.get("messageId").and_then(Value::as_str) {
                        Some(id) => id.to_string(),
                        None => self.made_id(),
                    };
                    events.push(SessionEvent::Text {
                        message_id,
                        delta: delta.to_string(),
                    });
                }
            }
            "tool_call" => {
                if let Some(tool_call_id) = tool_call_id_of(update) {
                    let title = update
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    events.push(SessionEvent::ToolCall {
                        tool_call_id: tool_call_id.to_string(),
                        title: title.to_string(),
                    });
                    // A replayed call carries its final status itself.
                    events.extend(result_of(tool_call_id, update));
                }
            }
            "tool_call_update" => {
                if let Some(tool_call_id) = tool_call_id_of(update) {
                    events.extend(result_of(tool_call_id, update));
                }
            }
            _ => {}
        }
        events
    }

    /// Ends the current message: the next chunk without an id gets a new `m<n>`.
    pub(super) fn end_message(&mut self) {
        self.message_id = None;
    }

    /// The id for an agent message chunk without one: the current one, or a new `m<n>`.
    fn made_id(&mut self) -> String {
        if let Some(id) = &self.message_id {
            return id.clone();
        }
        self.made += 1;
        let id = format!("m{}", self.made);
        self.message_id = Some(id.clone());
        id
    }
}

/// The tool call's result, when `update` has a final `status`.
fn result_of(tool_call_id: &str, update: &Value) -> Option<SessionEvent> {
    let ok = match update.get("status").and_then(Value::as_str) {
        Some("completed") => true,
        Some("failed") => false,
        _ => return None,
    };
    Some(SessionEvent::ToolResult {
        tool_call_id: tool_call_id.to_string(),
        ok,
    })
}

/// The text of an update's `content`, when that is a text block.
fn text_of(update: &Value) -> Option<&str> {
    let content = update.get("content")?;
    if content.get("type")?.as_str()? != "text" {
        return None;
    }
    content.get("text")?.as_str()
}

fn tool_call_id_of(update: &Value) -> Option<&str> {
    update.get("toolCallId")?.as_str()
}

/// A session's conversation, title and last change, from one `agy acp`: `session/list`, then
/// `session/load` (whose replay is the conversation), then `session/close`.
pub(super) async fn history(
    env: &AgentEnv,
    id: &str,
    cwd: &Path,
) -> Result<Transcript, DriverError> {
    if !valid_session_id(id) {
        return Err(DriverError::HistoryMissing);
    }
    let mut agy = ShortLived::start(env).await?;
    let read = read_history(&mut agy, id, cwd).await;
    agy.end().await;
    read
}

async fn read_history(
    agy: &mut ShortLived,
    id: &str,
    cwd: &Path,
) -> Result<Transcript, DriverError> {
    // Listed before the load: once a session is loaded, agy lists it with an `updatedAt` a few
    // seconds off its record's, which `list_existing` gives.
    let entry = match list(agy).await {
        Ok(entries) => entries
            .into_iter()
            .find(|entry| entry.get("sessionId").and_then(Value::as_str) == Some(id)),
        Err(DriverError::Protocol(_)) => None,
        Err(e) => return Err(e),
    };
    let mut replay = Replay::default();
    let params = json!({"sessionId": id, "cwd": cwd.to_string_lossy(), "mcpServers": []});
    let loaded = agy
        .request("session/load", params, |method, params| {
            if method == "session/update"
                && params.get("sessionId").and_then(Value::as_str) == Some(id)
                && let Some(update) = params.get("update")
            {
                replay.push(update);
            }
        })
        .await?;
    if loaded.is_err() {
        return Err(DriverError::HistoryMissing);
    }
    agy.send("session/close", json!({"sessionId": id})).await;
    Ok(Transcript {
        items: replay.items(),
        title: entry.as_ref().map(title_of),
        updated_at: entry.as_ref().and_then(updated_at_of),
    })
}

/// agy's session driver. agy has only its default account, so `AgentCtx::dir` is not used.
pub(super) struct AgySessions;

pub(super) static AGY_SESSIONS: AgySessions = AgySessions;

#[async_trait::async_trait]
impl SessionDriver for AgySessions {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        history(ctx.env, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        list_existing(ctx.env, cwd).await
    }

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        super::live::start(ctx.env, spec).await
    }
}
