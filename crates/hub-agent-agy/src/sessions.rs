use std::path::Path;
use std::time::Duration;

use hub_agent_base::AgentEnv;
use hub_agent_base::adapters::jsonrpc::{Header, RpcClient, RpcError};
use hub_agent_base::adapters::rfc3339;
use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, Folder, Item, LiveSession, SessionDriver, SessionEvent,
    StartSpec, StdioProcess, Transcript, Variables, ends_with_file, is_from_hub, split_pictures,
    starts_with_file, starts_with_picture, title_as_written, valid_session_id,
};
use serde_json::{Value, json};
use tokio::process::Command;

use super::Agy;
use super::tools::Tools;

const END_WAIT: Duration = Duration::from_secs(3);

pub(super) fn spawn_acp(
    env: &AgentEnv,
    dir: &Path,
    variables: &Variables,
) -> Result<RpcClient, DriverError> {
    let exe = env.find_cli(&Agy).ok_or(DriverError::CliNotFound)?;
    let mut cmd = Command::new(exe);
    cmd.arg("acp").current_dir(dir);
    variables.give_to(&mut cmd);
    let process = StdioProcess::spawn(cmd).map_err(|e| DriverError::Spawn(e.to_string()))?;
    Ok(RpcClient::new(process, Header::Required))
}

/// No `fs` or `terminal`: agy reads files and runs commands itself.
pub(super) fn initialize_params() -> Value {
    json!({"protocolVersion": 1, "clientCapabilities": {}})
}

pub(super) fn check_initialized(result: &Value) -> Result<(), DriverError> {
    if result.get("protocolVersion").is_none() {
        return Err(DriverError::Protocol(
            "initialize response has no protocolVersion".to_string(),
        ));
    }
    Ok(())
}

pub(super) struct ShortLived {
    client: RpcClient,
}

impl ShortLived {
    pub(super) async fn start(env: &AgentEnv) -> Result<ShortLived, DriverError> {
        let mut agy = ShortLived {
            client: spawn_acp(env, &env.home, &Variables::default())?,
        };
        let result = agy
            .request("initialize", initialize_params(), |_, _| {})
            .await?
            .map_err(|e| DriverError::Protocol(e.message))?;
        check_initialized(&result)?;
        Ok(agy)
    }

    pub(super) async fn request(
        &mut self,
        method: &str,
        params: Value,
        on_notification: impl FnMut(&str, &Value),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        self.client.call(method, params, on_notification).await
    }

    async fn send(&mut self, method: &str, params: Value) {
        let _ = self.client.request(method, params).await;
    }

    pub(super) async fn end(self) {
        self.client.end(END_WAIT).await;
    }
}

/// What agy writes as `updatedAt` when it has no time: `0001-01-01T00:00:00Z`.
const NO_TIME: i64 = -62_135_596_800;

async fn list(agy: &mut ShortLived) -> Result<Vec<Value>, DriverError> {
    let result = agy
        .request("session/list", json!({}), |_, _| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    entries_of(result)
}

pub(super) fn entries_of(result: Value) -> Result<Vec<Value>, DriverError> {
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

/// agy writes some folders as `/C:/Users/...`.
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

/// agy may have made it of the first message.
fn title_of(entry: &Value) -> String {
    entry
        .get("title")
        .and_then(Value::as_str)
        .map(title_as_written)
        .unwrap_or_default()
}

fn updated_at_of(entry: &Value) -> Option<i64> {
    entry
        .get("updatedAt")
        .and_then(Value::as_str)
        .and_then(rfc3339::parse)
        .filter(|&secs| secs != NO_TIME)
}

pub(super) fn in_folder(entries: &[Value], cwd: &Path, home: &Path) -> Vec<ExistingSession> {
    let wanted =
        dir_key_of(&cwd.to_string_lossy(), home).unwrap_or_else(|| hub_platform::dir_key(cwd));
    entries
        .iter()
        .filter(|entry| {
            entry
                .get("cwd")
                .and_then(Value::as_str)
                .and_then(|raw| dir_key_of(raw, home))
                .is_some_and(|key| key == wanted)
        })
        .filter_map(|entry| {
            Some(ExistingSession {
                agent_session_id: entry.get("sessionId")?.as_str()?.to_string(),
                title: title_of(entry),
                updated_at: updated_at_of(entry),
            })
        })
        .collect()
}

/// agy leaves sub-conversations out of the list itself.
pub(super) async fn list_existing(
    env: &AgentEnv,
    cwd: &Path,
) -> Result<Vec<ExistingSession>, DriverError> {
    let mut agy = ShortLived::start(env).await?;
    let listed = list(&mut agy).await;
    agy.end().await;
    Ok(in_folder(&listed?, cwd, &env.home))
}

pub(super) struct Replay {
    folder: Folder,
    user: Option<String>,
    updates: Updates,
}

impl Replay {
    pub(super) fn new(cwd: &Path) -> Replay {
        Replay {
            folder: Folder::new(),
            user: None,
            updates: Updates::replay(cwd),
        }
    }

    pub(super) fn push(&mut self, update: &Value) {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "user_message_chunk" {
            if let Some(text) = text_of(update) {
                if self.user.as_deref().is_some_and(|last| is_next(last, text)) {
                    self.end_user();
                }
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

    pub(super) fn into_parts(mut self) -> (Vec<Item>, Updates) {
        self.end_user();
        (self.folder.items(), self.updates)
    }
}

/// agy sends the messages it read together one after another, with nothing between them.
/// agy 1.6.4 sends a mail whole, as one chunk.
fn is_next(last: &str, text: &str) -> bool {
    let has_attachments = ends_with_file(last) || !split_pictures(last).1.is_empty();
    let starts_with_attachment = starts_with_file(text) || starts_with_picture(text);
    is_from_hub(last)
        || is_from_hub(text)
        || (has_attachments && !text.starts_with('\n'))
        || (starts_with_attachment && !last.ends_with('\n'))
}

pub(super) struct Updates {
    tools: Tools,
    message_id: Option<String>,
    made: u64,
    segment: Option<Segment>,
    replaying: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Text,
    Thought,
}

impl Updates {
    pub(super) fn new(cwd: &Path) -> Updates {
        Updates {
            tools: Tools::new(cwd),
            message_id: None,
            made: 0,
            segment: None,
            replaying: false,
        }
    }

    pub(super) fn replay(cwd: &Path) -> Updates {
        Updates {
            replaying: true,
            ..Updates::new(cwd)
        }
    }

    pub(super) fn go_live(&mut self) {
        self.replaying = false;
    }

    pub(super) fn events(&mut self, update: &Value) -> Vec<SessionEvent> {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let segment = match kind {
            "agent_message_chunk" => Some(Segment::Text),
            "agent_thought_chunk" => Some(Segment::Thought),
            _ => None,
        };
        if segment.is_none() || segment != self.segment {
            self.end_message();
        }
        self.segment = segment;
        let mut events = Vec::new();
        match kind {
            "agent_message_chunk" => {
                if let Some(delta) = text_of(update) {
                    let message_id = self.chunk_id(update);
                    events.push(SessionEvent::Text {
                        message_id,
                        delta: delta.to_string(),
                    });
                }
            }
            "agent_thought_chunk" if !self.replaying => {
                if let Some(delta) = text_of(update).filter(|t| !t.is_empty()) {
                    let message_id = self.chunk_id(update);
                    events.push(SessionEvent::Thinking {
                        message_id,
                        delta: delta.to_string(),
                    });
                }
            }
            "tool_call" => {
                if let Some(tool_call_id) = tool_call_id_of(update) {
                    events.extend(self.tools.call(tool_call_id, update));
                }
            }
            "tool_call_update" => {
                if let Some(tool_call_id) = tool_call_id_of(update) {
                    events.extend(self.tools.update(tool_call_id, update));
                }
            }
            "usage_update" => {
                let count = |key: &str| update.get(key).and_then(Value::as_u64);
                if let (Some(used), Some(size)) = (count("used"), count("size"))
                    && size > 0
                {
                    events.push(SessionEvent::Usage { used, size });
                }
            }
            _ => {}
        }
        events
    }

    pub(super) fn end_message(&mut self) {
        self.message_id = None;
        self.segment = None;
    }

    fn chunk_id(&mut self, update: &Value) -> String {
        match update.get("messageId").and_then(Value::as_str) {
            Some(id) => id.to_string(),
            None => self.made_id(),
        }
    }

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

pub(super) fn text_of(update: &Value) -> Option<&str> {
    let content = update.get("content")?;
    if content.get("type")?.as_str()? != "text" {
        return None;
    }
    content.get("text")?.as_str()
}

fn tool_call_id_of(update: &Value) -> Option<&str> {
    update.get("toolCallId")?.as_str()
}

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
    // seconds off its record's.
    let entry = match list(agy).await {
        Ok(entries) => entries
            .into_iter()
            .find(|entry| entry.get("sessionId").and_then(Value::as_str) == Some(id)),
        Err(DriverError::Protocol(_)) => None,
        Err(e) => return Err(e),
    };
    let mut replay = Replay::new(cwd);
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
        // agy's records do not tell a name the user gave from one agy made.
        title_by_user: false,
        updated_at: entry.as_ref().and_then(updated_at_of),
    })
}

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
