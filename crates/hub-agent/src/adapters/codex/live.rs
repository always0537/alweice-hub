//! A running Codex conversation: one `codex app-server` per conversation (ADR-31-3), one thread
//! in it. `thread/start` or `thread/resume` opens it.

use std::collections::VecDeque;
use std::path::Path;

use serde_json::{Value, json};

use super::server::{handshake, spawn};
use super::{rollout, sessions};
use crate::adapters::jsonrpc::{MessageOrExit, RpcClient, RpcMessage};
use crate::agent_mcp::SERVER_NAME;
use crate::session::{
    AgentCtx, AgentMcpSpec, Answer, Choice, DriverError, Item, LiveSession, Reply, SessionEvent,
    StartSpec, valid_session_id,
};

#[cfg(test)]
mod tests;

/// The mode every conversation starts in (PRD decisions 5, 6).
const AUTO_MODE: &str = "auto";

/// The modes offered, in the menu's order.
const MODES: [(&str, &str); 3] = [
    ("read-only", "Read Only"),
    (AUTO_MODE, "Default"),
    ("full-access", "Full Access"),
];

/// A running `codex app-server` with one thread. See the module documentation.
pub(super) struct CodexLive {
    client: RpcClient,
    /// This conversation's thread; notifications of any other thread are a child's.
    thread_id: String,
    /// Events read but not handed out yet.
    queue: VecDeque<SessionEvent>,
    /// Lines to write on stdin before reading on. Kept here so a `next_event` cancelled part
    /// way still writes them.
    outbox: VecDeque<Value>,
    /// `Exited` has been handed out.
    exited: bool,
}

impl CodexLive {
    fn new(client: RpcClient, thread_id: String) -> CodexLive {
        CodexLive {
            client,
            thread_id,
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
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

    /// Takes in one message read while the conversation runs.
    fn take(&mut self, message: RpcMessage) {
        let _ = message;
    }
}

/// The overrides `thread/start` and `thread/resume` carry: Codex keeps the approval policy of
/// a resumed thread but not its sandbox, so a resume without them would run read-only.
fn thread_params(cwd: &Path, mcp: Option<&AgentMcpSpec>) -> Value {
    let mut params = json!({
        "cwd": cwd.to_string_lossy(),
        "approvalPolicy": "on-request",
        "sandbox": "workspace-write",
        "approvalsReviewer": "user",
        "config": {"model_reasoning_summary": "detailed"},
    });
    if let Some(mcp) = mcp {
        let tools: serde_json::Map<String, Value> = mcp
            .auto_allow
            .iter()
            .map(|tool| (tool.clone(), json!({"approval_mode": "approve"})))
            .collect();
        params["developerInstructions"] = json!(mcp.guide_text);
        // The key rides on stdin, never on the command line or in config.toml.
        params["config"]["mcp_servers"] = json!({
            SERVER_NAME: {
                "url": mcp.mcp_url,
                "http_headers": {"Authorization": format!("Bearer {}", mcp.key)},
                "default_tools_approval_mode": "prompt",
                "tools": tools,
            }
        });
        params["config"]["sandbox_workspace_write"] =
            json!({"writable_roots": extra_dirs(Some(mcp))});
    }
    params
}

/// The Hub's extra folders as Codex takes them.
fn extra_dirs(mcp: Option<&AgentMcpSpec>) -> Vec<String> {
    mcp.map(|mcp| {
        mcp.extra_dirs
            .iter()
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect()
    })
    .unwrap_or_default()
}

/// Sends a request while starting and waits for its response; a JSON-RPC error is `Rejected`.
/// Notifications meanwhile are dropped: nothing has started yet.
async fn call(client: &mut RpcClient, method: &str, params: Value) -> Result<Value, DriverError> {
    client
        .call(method, params, |_, _| {})
        .await?
        .map_err(|e| DriverError::Rejected(e.message))
}

/// Codex on Windows runs commands in a sandbox the user sets up once. Without it a thread still
/// starts, but every command fails 15 to 28 seconds later with nothing shown, so the
/// conversation is refused up front (PRD decision 15).
async fn check_sandbox(client: &mut RpcClient, initialize: &Value) -> Result<(), DriverError> {
    if initialize.get("platformOs").and_then(Value::as_str) != Some("windows") {
        return Ok(());
    }
    // The method takes no params; Codex 0.149.1 takes `null` for none.
    let result = call(client, "windowsSandbox/readiness", Value::Null).await?;
    let status = result
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if status == "ready" {
        return Ok(());
    }
    client.kill();
    Err(DriverError::Rejected(format!(
        "Codex's Windows sandbox is not set up ({status}). Run codex in a terminal to set it \
         up, then try again."
    )))
}

/// The conversation's content so far, from Codex's record at `raw` (ADR-31-2). The thread is
/// already open, so a record that cannot be read leaves it empty rather than failing the start.
async fn history(ctx: AgentCtx<'_>, raw: Option<&str>, cwd: &Path) -> Vec<Item> {
    let Some(Ok(record)) = raw.map(|raw| sessions::record_path(ctx, raw)) else {
        return Vec::new();
    };
    let cwd = cwd.to_path_buf();
    // The record may be several MB.
    match tokio::task::spawn_blocking(move || rollout::read(&record, &cwd)).await {
        Ok(Ok(items)) => items,
        _ => Vec::new(),
    }
}

/// The models to pick from: the visible ones of `model/list` (its first page), and the current
/// one last when it is not among them (a model set in the user's config may not be listed).
fn models(list: Option<&Value>, current: Option<&str>) -> Vec<Choice> {
    let mut models: Vec<Choice> = list
        .and_then(|list| list.get("data"))
        .and_then(Value::as_array)
        .map(|data| {
            data.iter()
                .filter(|model| model.get("hidden") != Some(&Value::Bool(true)))
                .filter_map(|model| {
                    let id = model.get("id")?.as_str()?;
                    let name = model
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or(id);
                    Some(Choice {
                        id: id.to_string(),
                        name: name.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(current) = current
        && !models.iter().any(|model| model.id == current)
    {
        models.push(Choice {
            id: current.to_string(),
            name: current.to_string(),
        });
    }
    models
}

fn modes() -> Vec<Choice> {
    MODES
        .iter()
        .map(|(id, name)| Choice {
            id: id.to_string(),
            name: name.to_string(),
        })
        .collect()
}

/// Starts `codex app-server` in `spec.cwd` for a new conversation or to go on with
/// `spec.resume`: see [`crate::session::SessionDriver::start`]. Keeps no timer: the caller
/// bounds the wait.
pub(super) async fn start(
    ctx: AgentCtx<'_>,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    if let Some(id) = &spec.resume
        && !valid_session_id(id)
    {
        return Err(DriverError::HistoryMissing);
    }
    // Dropping the client on any error below kills the process.
    let mut client = spawn(ctx, &spec.cwd)?;
    let initialize = handshake(&mut client).await?;
    check_sandbox(&mut client, &initialize).await?;
    let mut params = thread_params(&spec.cwd, spec.agent_mcp.as_ref());
    let method = match &spec.resume {
        None => "thread/start",
        Some(id) => {
            params["threadId"] = json!(id);
            "thread/resume"
        }
    };
    let result = call(&mut client, method, params).await?;
    let thread = result.get("thread");
    let Some(thread_id) = thread
        .and_then(|thread| thread.get("id"))
        .and_then(Value::as_str)
        .filter(|id| valid_session_id(id))
    else {
        return Err(DriverError::Protocol(format!(
            "{method} response has no thread id"
        )));
    };
    let mut live = CodexLive::new(client, thread_id.to_string());
    if spec.resume.is_some() {
        let raw = thread
            .and_then(|thread| thread.get("path"))
            .and_then(Value::as_str);
        let items = history(ctx, raw, &spec.cwd).await;
        live.queue.push_back(SessionEvent::History { items });
    }
    let model = result.get("model").and_then(Value::as_str);
    let list = call(&mut live.client, "model/list", json!({})).await.ok();
    live.queue.push_back(SessionEvent::Ready {
        agent_session_id: live.thread_id.clone(),
        models: models(list.as_ref(), model),
        model: model.map(str::to_string),
        modes: modes(),
        mode: Some(AUTO_MODE.to_string()),
    });
    Ok(Box::new(live))
}

/// What the methods not done yet answer.
fn not_yet() -> DriverError {
    DriverError::Rejected("not yet".to_string())
}

#[async_trait::async_trait]
impl LiveSession for CodexLive {
    fn agent_session_id(&self) -> &str {
        &self.thread_id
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

    async fn prompt(&mut self, text: &str) -> Result<(), DriverError> {
        let _ = text;
        Err(not_yet())
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        Err(not_yet())
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        let _ = (request_id, answer);
        Err(not_yet())
    }

    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        let _ = model;
        Err(not_yet())
    }

    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let _ = mode;
        Err(not_yet())
    }

    /// Codex ends at the end of its stdin.
    async fn close(&mut self) {
        self.client.process().close_stdin();
    }

    fn kill(&mut self) {
        self.client.kill();
    }
}
