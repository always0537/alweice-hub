//! The official Claude Agent SDK (Python) is the only description of the control protocol. What it
//! does not have is written from recordings of Claude Code: `rename_session` (2.1.346),
//! `get_settings` and `apply_flag_settings` (2.1.358), `background_tasks`, the `send_now` and
//! `cancel_queued` of `interrupt`, and which prompts were read (2.1.356).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use hub_agent_base::AgentKind;
use hub_agent_base::agent_mcp::{SERVER_NAME, TOOL_TIMEOUT};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, Choice, ContextPart, ContextParts, ContextReply, DriverError,
    HubCommand, LineOrExit, LiveSession, PluginSwitches, Prompt, REPLIED, Reply, RequestOutcome,
    SessionEvent, StartSpec, StdioProcess, Trigger, WordsFrom, command, valid_session_id,
};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::task::JoinHandle;

use super::Claude;
use super::paths::read_session_file;
use super::sessions::{account_dir, read_history};
use super::title::{agent_title_of, custom_title_of, head_and_tail};

mod background;
mod control;
mod stream;
mod unread;

#[cfg(test)]
mod tests;

/// Sent as `CLAUDE_AGENT_SDK_VERSION`. A ported function may name a newer version it was checked
/// against.
pub(super) const SDK_VERSION: &str = "0.2.190";

const READS_SESSION_STATE: &str = "CLAUDE_CODE_SDK_READS_SESSION_STATE";

/// Claude Code 2.1.340 refuses `bypassPermissions` without `--dangerously-skip-permissions`, and
/// takes `manual` as `default`; the SDK's list of modes has no `manual`.
const MODES: [(&str, &str); 5] = [
    ("default", "Ask before edits"),
    ("acceptEdits", "Accept edits"),
    ("plan", "Plan"),
    ("dontAsk", "Don't ask"),
    ("auto", "Auto"),
];

#[derive(Debug, Clone, Copy)]
pub(super) enum Launch<'a> {
    New(&'a str),
    Resume(&'a str),
}

/// ported from claude-agent-sdk 0.2.205 _internal/transport/subprocess_cli.py _build_command
///
/// `--settings` and its value are two arguments, as in the SDK: Claude Code 2.0.69 and older do not
/// read `--settings=<value>`.
///
/// Differences from the SDK, on purpose:
/// - The guide goes out as `--append-system-prompt-file=<file>`, not
///   `--append-system-prompt=<text>`: it has several lines, and Rust's std refuses `\r` and `\n` in
///   the arguments of a batch file (npm's `claude.cmd`). The SDK refuses a `.cmd` CLI
///   (`_reject_windows_batch_cli`).
/// - `--mcp-config=<JSON>` is one argument, where the SDK writes two: `--mcp-config <configs...>`
///   takes any number of values, so this keeps the end of the value clear.
/// - The MCP server has a `timeout`, which the SDK's `McpHttpServerConfig` does not list; Claude
///   Code reads it all the same.
pub(super) fn args(
    launch: Launch<'_>,
    agent_mcp: Option<&AgentMcpSpec>,
    plugins: Option<&PluginSwitches>,
) -> Vec<String> {
    let session = match launch {
        Launch::New(id) => format!("--session-id={id}"),
        Launch::Resume(id) => format!("--resume={id}"),
    };
    let mut out: Vec<String> = ["--output-format", "stream-json", "--verbose"]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
    if let Some(mcp) = agent_mcp {
        out.push(format!(
            "--append-system-prompt-file={}",
            mcp.guide_file.display()
        ));
        if mcp.allow_all {
            out.push(format!("--allowedTools=mcp__{SERVER_NAME}"));
        } else if !mcp.auto_allow.is_empty() {
            let tools: Vec<String> = mcp
                .auto_allow
                .iter()
                .map(|tool| format!("mcp__{SERVER_NAME}__{tool}"))
                .collect();
            out.push(format!("--allowedTools={}", tools.join(",")));
        }
    }
    out.extend(
        [
            "--permission-prompt-tool=stdio",
            "--permission-mode=auto",
            &session,
            "--settings",
            &settings(plugins),
        ]
        .iter()
        .map(|arg| arg.to_string()),
    );
    if let Some(mcp) = agent_mcp {
        // `--add-dir <directories...>` takes any number of values: one `=` argument each.
        out.extend(
            mcp.extra_dirs
                .iter()
                .map(|dir| format!("--add-dir={}", dir.display())),
        );
        out.push(format!("--mcp-config={}", mcp_config(mcp)));
    }
    out.extend(
        [
            "--include-partial-messages",
            "--replay-user-messages",
            "--input-format",
            "stream-json",
        ]
        .iter()
        .map(|arg| arg.to_string()),
    );
    out
}

fn settings(plugins: Option<&PluginSwitches>) -> String {
    let mut settings = json!({"showThinkingSummaries": true});
    if let Some(plugins) = plugins.filter(|plugins| !plugins.switches.is_empty()) {
        settings["enabledPlugins"] = plugins.by_id().collect();
    }
    settings.to_string()
}

/// Without a `timeout` Claude Code 2.1.358 gives up on a call after 60 seconds.
fn mcp_config(mcp: &AgentMcpSpec) -> String {
    json!({"mcpServers": {SERVER_NAME: {
        "type": "http",
        "url": mcp.mcp_url,
        "headers": {"Authorization": format!("Bearer {}", mcp.key)},
        "timeout": TOOL_TIMEOUT.as_millis() as u64,
    }}})
    .to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChildEnv {
    pub set: Vec<(OsString, OsString)>,
    pub remove: Vec<OsString>,
}

/// ported from claude-agent-sdk 0.2.190 _internal/transport/subprocess_cli.py connect (the
/// environment it builds). The entrypoint `local-agent` makes the session show up in Claude Code's
/// own `/resume` list. No derived `client_app`: the SDK derives it only for the CLI it bundles.
///
/// Difference, on purpose: the default account removes an inherited `CLAUDE_CONFIG_DIR`. The SDK
/// leaves it, as `options.env` can only set variables; here it would run the session in another
/// account.
pub(super) fn child_env(
    inherited: &[(OsString, OsString)],
    dir: Option<&Path>,
    cwd: &Path,
) -> ChildEnv {
    let mut set: Vec<(OsString, OsString)> =
        vec![("CLAUDE_CODE_ENTRYPOINT".into(), "local-agent".into())];
    let mut remove: Vec<OsString> = vec![
        // With it the CLI takes itself to run inside another Claude Code.
        "CLAUDECODE".into(),
        // A label from an outer SDK session names that session's app.
        "CLAUDE_AGENT_SDK_DERIVED_CLIENT_APP".into(),
    ];
    match dir {
        Some(d) => set.push(("CLAUDE_CONFIG_DIR".into(), d.as_os_str().to_owned())),
        None => remove.push("CLAUDE_CONFIG_DIR".into()),
    }
    set.push(("CLAUDE_AGENT_SDK_VERSION".into(), SDK_VERSION.into()));
    let has_reads = inherited.iter().any(|(key, _)| {
        key.to_str()
            .is_some_and(|k| k.eq_ignore_ascii_case(READS_SESSION_STATE))
    });
    if !has_reads {
        set.push((READS_SESSION_STATE.into(), "1".into()));
    }
    set.push(("PWD".into(), cwd.as_os_str().to_owned()));
    ChildEnv { set, remove }
}

enum Pending {
    Interrupt(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Model(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    Mode(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    StopTask(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    ToBackground(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    StopStep(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Rename(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Usage,
    ContextParts(tokio::sync::oneshot::Sender<Result<ContextParts, DriverError>>),
    Effort(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
    Settings(Asker),
}

enum Asker {
    Nobody,
    Model(tokio::sync::oneshot::Sender<Result<(), DriverError>>),
    Effort(
        tokio::sync::oneshot::Sender<Result<(), DriverError>>,
        String,
    ),
}

#[derive(Debug, Default)]
struct Manual {
    ended: bool,
    ok: bool,
    error: Option<String>,
    synthetic: Option<String>,
}

#[derive(Debug, Clone)]
struct Model {
    value: String,
    name: String,
    resolved: Option<String>,
    efforts: Vec<Choice>,
}

pub(super) struct ClaudeLive {
    process: StdioProcess,
    session_id: String,
    account: PathBuf,
    cwd: PathBuf,
    title_task: Option<JoinHandle<Option<(String, bool)>>>,
    title: Option<(String, bool)>,
    queue: VecDeque<SessionEvent>,
    outbox: VecDeque<Value>,
    requests: HashMap<String, control::Asked>,
    pending: HashMap<String, Pending>,
    sent: u64,
    models: Vec<Model>,
    model: Option<String>,
    effort: Option<String>,
    tells_settings: bool,
    /// A model switch does not change it: the next turn's `init` names the new model.
    init_model: Option<String>,
    mode: Option<String>,
    message_id: Option<String>,
    unnamed: u64,
    tool_calls: HashMap<String, String>,
    in_turn: bool,
    interrupted: bool,
    manual: Option<Manual>,
    auto_running: bool,
    usage_after_result: bool,
    tells_state: bool,
    unread: VecDeque<unread::Unread>,
    /// A CLI that never says of a prompt that it was read is too old to.
    tells_reads: bool,
    step_stop: unread::StepStop,
    work: background::Work,
    exited: bool,
}

impl ClaudeLive {
    fn new(
        process: StdioProcess,
        session_id: String,
        account: PathBuf,
        cwd: PathBuf,
    ) -> ClaudeLive {
        ClaudeLive {
            process,
            session_id,
            account,
            cwd,
            title_task: None,
            title: None,
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
            requests: HashMap::new(),
            pending: HashMap::new(),
            sent: 0,
            models: Vec::new(),
            model: None,
            effort: None,
            tells_settings: false,
            init_model: None,
            mode: None,
            message_id: None,
            unnamed: 0,
            tool_calls: HashMap::new(),
            in_turn: false,
            interrupted: false,
            manual: None,
            auto_running: false,
            usage_after_result: false,
            tells_state: false,
            unread: VecDeque::new(),
            tells_reads: false,
            step_stop: unread::StepStop::No,
            work: background::Work::default(),
            exited: false,
        }
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _send_control_request (the id)
    fn next_request_id(&mut self) -> String {
        self.sent += 1;
        let random = uuid::Uuid::new_v4().simple().to_string();
        format!("req_{}_{}", self.sent, &random[..8])
    }

    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query (the message for a
    /// string prompt). Checked against 0.2.205: _internal/query.py stamp_user_message changes
    /// nothing without `verbatim_prompts`, which the Hub does not set.
    ///
    /// Difference, on purpose: Query.track_prompt gives a `uuid` only when `read_until_idle` is on;
    /// the Hub gives one to the prompts it has to tell apart.
    async fn send_user(&mut self, prompt: &Prompt, uuid: Option<&str>) -> Result<(), DriverError> {
        let mut message = json!({
            "type": "user",
            "message": {"role": "user", "content": content_of(prompt)},
            "parent_tool_use_id": null,
            "session_id": "default",
        });
        if let Some(uuid) = uuid {
            message["uuid"] = json!(uuid);
        }
        self.process.send_line(&message).await
    }

    async fn send_request(&mut self, request: Value) -> Result<String, DriverError> {
        let request_id = self.next_request_id();
        let line = json!({"type": "control_request", "request_id": request_id, "request": request});
        self.process.send_line(&line).await?;
        Ok(request_id)
    }

    async fn close_requests(&mut self) -> Result<(), DriverError> {
        let mut waiting: Vec<String> = self.requests.keys().cloned().collect();
        waiting.sort();
        for id in waiting {
            let line = control::success(&self.requests[&id].request_id, control::not_answered());
            self.process.send_line(&line).await?;
            self.requests.remove(&id);
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: id,
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
        Ok(())
    }

    /// ported from claude-agent-sdk 0.2.193 client.py get_context_usage (the request)
    fn ask_usage(&mut self) {
        self.ask_later("get_context_usage", Pending::Usage);
    }

    /// ported from claude-agent-sdk 0.2.193 _internal/query.py _send_control_request (the line; the
    /// wait for the answer is `next_event`'s)
    fn ask_later(&mut self, subtype: &str, pending: Pending) {
        let request_id = self.next_request_id();
        self.outbox.push_back(json!({
            "type": "control_request",
            "request_id": request_id,
            "request": {"subtype": subtype},
        }));
        self.pending.insert(request_id, pending);
    }

    /// The CLI may pick another effort for this model.
    fn model_changed(&mut self, model: String, asker: Asker) {
        let before = (self.efforts(), self.effort.take());
        self.model = Some(model.clone());
        self.queue.push_back(SessionEvent::ModelChanged { model });
        let efforts = self.efforts();
        if before != (efforts.clone(), None) {
            self.queue.push_back(SessionEvent::EffortChanged {
                efforts,
                effort: None,
            });
        }
        self.ask_later("get_settings", Pending::Settings(asker));
    }

    fn efforts(&self) -> Vec<Choice> {
        self.models
            .iter()
            .find(|model| Some(&model.value) == self.model.as_ref())
            .map(|model| model.efforts.clone())
            .unwrap_or_default()
    }

    /// Nothing else of the answer may be read or logged: it has all the user's settings.
    fn effort_of(&self, settings: &Value) -> Option<String> {
        settings
            .pointer("/applied/effort")
            .and_then(Value::as_str)
            .filter(|_| !self.efforts().is_empty())
            .map(str::to_string)
    }

    async fn flush(&mut self) {
        while let Some(line) = self.outbox.pop_front() {
            if self.process.send_line(&line).await.is_err() {
                self.outbox.clear();
                return;
            }
        }
    }

    fn take_line(&mut self, line: Value) {
        self.take_line_events(&line);
        if let Some(items) = self.work.changed() {
            self.queue.push_back(SessionEvent::Background { items });
        }
    }

    fn take_line_events(&mut self, line: &Value) {
        let Some(kind) = line.get("type").and_then(Value::as_str) else {
            return;
        };
        match kind {
            "control_response" => self.take_response(line),
            "control_request" => {
                // The SDK calls the callback only for a request with a `request_id`.
                let request = line.get("request").unwrap_or(&Value::Null);
                if line.get("request_id").is_some()
                    && request.get("subtype").and_then(Value::as_str) == Some("hook_callback")
                    && request.get("callback_id").and_then(Value::as_str)
                        == Some(control::STOP_HOOK)
                {
                    let empty = Value::Object(serde_json::Map::new());
                    self.work
                        .take_stop_hook(request.get("input").unwrap_or(&empty));
                }
                match control::incoming(line) {
                    control::Incoming::Answer(reply) => self.outbox.push_back(reply),
                    control::Incoming::Ask(asked) => {
                        let request = asked.request.clone();
                        self.requests.insert(request.request_id.clone(), *asked);
                        self.queue.push_back(SessionEvent::Request(request));
                    }
                    control::Incoming::Nothing => {}
                }
            }
            // ported from claude-agent-sdk 0.2.190 _internal/query.py _read_messages (the CLI
            // gave up on the request: nothing is written back)
            "control_cancel_request" => {
                let Some(id) = line.get("request_id").map(control::id_text) else {
                    return;
                };
                if self.requests.remove(&id).is_some() {
                    self.queue.push_back(SessionEvent::RequestClosed {
                        request_id: id,
                        outcome: RequestOutcome::Cancelled,
                        label: None,
                        by: None,
                    });
                }
            }
            kind => self.take_message(kind, line),
        }
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _read_messages (an `error` answer is
    /// the error, its text `error` or `Unknown error`) and _send_control_request (a success
    /// answer's `response` is the result)
    fn take_response(&mut self, line: &Value) {
        let response = line.get("response").unwrap_or(&Value::Null);
        let Some(id) = response.get("request_id").map(control::id_text) else {
            return;
        };
        let Some(pending) = self.pending.remove(&id) else {
            return;
        };
        let result = if response.get("subtype").and_then(Value::as_str) == Some("error") {
            let text = response
                .get("error")
                .map_or_else(|| "Unknown error".to_string(), control::py_str);
            Err(DriverError::Rejected(text))
        } else {
            Ok(())
        };
        let ok = result.is_ok();
        match pending {
            Pending::Interrupt(reply) => {
                let _ = reply.send(result);
                self.stop_answered(ok, response);
            }
            Pending::Model(reply, model) => {
                if ok && self.tells_settings {
                    self.model_changed(model, Asker::Model(reply));
                } else {
                    let _ = reply.send(result);
                    if ok {
                        self.model_changed(model, Asker::Nobody);
                    }
                }
            }
            Pending::Mode(reply, mode) => {
                let _ = reply.send(result);
                if ok {
                    self.mode = Some(mode.clone());
                    self.queue.push_back(SessionEvent::ModeChanged { mode });
                }
            }
            Pending::StopTask(reply) | Pending::Rename(reply) | Pending::ToBackground(reply) => {
                let _ = reply.send(result);
            }
            Pending::StopStep(reply) => {
                let _ = reply.send(result);
                self.step_stop_answered(response);
            }
            Pending::Usage => {
                let data = response.get("response").unwrap_or(&Value::Null);
                if ok && let Some((used, size)) = starting_usage(data) {
                    self.queue.push_back(SessionEvent::Usage { used, size });
                }
            }
            Pending::ContextParts(reply) => {
                let data = response.get("response").unwrap_or(&Value::Null);
                let _ = reply.send(result.and_then(|()| context_parts_of(data)));
            }
            Pending::Effort(reply, effort) => {
                if ok {
                    // Claude Code answers so to any value, also one it does not know.
                    self.ask_later(
                        "get_settings",
                        Pending::Settings(Asker::Effort(reply, effort)),
                    );
                } else {
                    let _ = reply.send(result);
                }
            }
            Pending::Settings(asked) => {
                let effort = response
                    .get("response")
                    .filter(|_| ok)
                    .and_then(|settings| self.effort_of(settings));
                match asked {
                    Asker::Nobody => {}
                    Asker::Model(reply) => {
                        let _ = reply.send(Ok(()));
                    }
                    Asker::Effort(reply, wanted) => {
                        let taken = if effort.as_ref() == Some(&wanted) {
                            Ok(())
                        } else {
                            Err(DriverError::Rejected(format!(
                                "{} didn't take the effort {wanted}",
                                Claude.kind_name()
                            )))
                        };
                        let _ = reply.send(taken);
                    }
                }
                if effort != self.effort {
                    self.effort = effort.clone();
                    self.queue.push_back(SessionEvent::EffortChanged {
                        efforts: self.efforts(),
                        effort,
                    });
                }
            }
        }
    }

    fn read_title(&mut self) {
        let (account, cwd, id) = (
            self.account.clone(),
            self.cwd.clone(),
            self.session_id.clone(),
        );
        self.title_task = Some(tokio::task::spawn_blocking(move || {
            let file = read_session_file(&account, &cwd, &id)?;
            let (head, tail) = head_and_tail(file.content.as_bytes());
            let by_user = custom_title_of(&head, &tail).is_some();
            agent_title_of(&head, &tail).map(|title| (title, by_user))
        }));
    }

    async fn new_title(&mut self) -> Option<(String, bool)> {
        let task = self.title_task.as_mut()?;
        let title = task.await.ok().flatten();
        self.title_task = None;
        let title = title.filter(|t| self.title.as_ref() != Some(t))?;
        self.title = Some(title.clone());
        Some(title)
    }

    async fn send_pending(
        &mut self,
        request: Value,
        pending: impl FnOnce(tokio::sync::oneshot::Sender<Result<(), DriverError>>) -> Pending,
    ) -> Result<Reply, DriverError> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let id = self.send_request(request).await?;
        self.pending.insert(id, pending(reply));
        Ok(receiver)
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py _send_control_request and
    /// _read_messages (an `error` answer becomes the error)
    async fn call(&mut self, request: Value) -> Result<Value, DriverError> {
        let request_id = self.send_request(request).await.ok();
        loop {
            self.flush().await;
            let line = match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => line,
                LineOrExit::Exited(info) => {
                    return Err(DriverError::Spawn(
                        info.reason().unwrap_or_else(|| "exit code 0".to_string()),
                    ));
                }
            };
            let response = line.get("response");
            let is_answer = line.get("type").and_then(Value::as_str) == Some("control_response")
                && response
                    .and_then(|r| r.get("request_id"))
                    .and_then(Value::as_str)
                    == request_id.as_deref();
            if !is_answer {
                self.take_line(line);
                continue;
            }
            let response = response.unwrap_or(&Value::Null);
            if response.get("subtype").and_then(Value::as_str) == Some("error") {
                let text = response
                    .get("error")
                    .map_or_else(|| "Unknown error".to_string(), control::py_str);
                return Err(DriverError::Protocol(text));
            }
            let data = response.get("response").cloned().unwrap_or(Value::Null);
            self.flush().await;
            return Ok(data);
        }
    }

    /// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.initialize (the request: the
    /// Hub has no agents or other options, so only `subtype` and `hooks`)
    async fn initialize(&mut self) -> Result<Option<String>, DriverError> {
        let data = self
            .call(json!({"subtype": "initialize", "hooks": control::hooks()}))
            .await?;
        let Some(models) = data.get("models").and_then(Value::as_array) else {
            return Err(DriverError::Protocol(
                "initialize response has no models".to_string(),
            ));
        };
        self.models = models
            .iter()
            .filter_map(|model| {
                let value = model.get("value")?.as_str()?.to_string();
                let name = model
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(&value)
                    .to_string();
                let resolved = model
                    .get("resolvedModel")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let efforts = model
                    .get("supportedEffortLevels")
                    .and_then(Value::as_array)
                    .map(|levels| levels.iter().filter_map(Value::as_str))
                    .map(|levels| levels.map(Choice::effort).collect())
                    .unwrap_or_default();
                Some(Model {
                    value,
                    name,
                    resolved,
                    efforts,
                })
            })
            .collect();
        self.mode = data
            .get("current_permission_mode")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(self.mode.clone())
    }

    /// `initialize` does not say which model the session uses.
    ///
    /// ported from claude-agent-sdk 0.2.190 client.py get_context_usage (the request) and types.py
    /// ContextUsageResponse (model, totalTokens, rawMaxTokens)
    async fn starting_model(&mut self) -> (Option<String>, Option<(u64, u64)>) {
        let call = self.call(json!({"subtype": "get_context_usage"}));
        let Ok(Ok(data)) = tokio::time::timeout(USAGE_WAIT, call).await else {
            return (None, None);
        };
        let model = data
            .get("model")
            .and_then(Value::as_str)
            .map(|id| pick_model(&self.models, id));
        (model, starting_usage(&data))
    }

    /// A CLI without `get_settings` answers with an error.
    async fn starting_effort(&mut self) -> Option<String> {
        let call = self.call(json!({"subtype": "get_settings"}));
        let settings = tokio::time::timeout(USAGE_WAIT, call).await.ok()?.ok()?;
        self.tells_settings = true;
        self.effort_of(&settings)
    }
}

fn content_of(prompt: &Prompt) -> Value {
    if prompt.pictures.is_empty() {
        return json!(prompt.text);
    }
    let mut blocks: Vec<Value> = prompt
        .pictures
        .iter()
        .map(|picture| {
            json!({"type": "image", "source": {
                "type": "base64",
                "media_type": picture.media_type,
                "data": &*picture.base64,
            }})
        })
        .collect();
    if !prompt.text.is_empty() {
        blocks.push(json!({"type": "text", "text": prompt.text}));
    }
    json!(blocks)
}

/// Not `maxTokens`: the SDK documents it as the maximum less the autocompact buffer, while a turn's
/// `result` gives the raw context window.
///
/// ported from claude-agent-sdk 0.2.190 types.py ContextUsageResponse (totalTokens, rawMaxTokens),
/// the answer of client.py get_context_usage
fn starting_usage(data: &Value) -> Option<(u64, u64)> {
    let used = data.get("totalTokens")?.as_u64()?;
    let size = data
        .get("rawMaxTokens")?
        .as_u64()
        .filter(|size| *size > 0)?;
    Some((used, size))
}

/// ported from claude-agent-sdk 0.2.205 types.py ContextUsageResponse (categories) and
/// ContextUsageCategory (name, tokens), the answer of client.py get_context_usage
///
/// `kind` is not in those types: Claude Code 2.1.358 was seen to send it.
fn context_parts_of(data: &Value) -> Result<ContextParts, DriverError> {
    let (used, size) = starting_usage(data)
        .ok_or_else(|| DriverError::Protocol("no totals of the context".to_string()))?;
    let categories = data.get("categories").and_then(Value::as_array);
    let mut parts: Vec<ContextPart> = categories
        .into_iter()
        .flatten()
        .filter(|category| category["kind"] == "used")
        .filter_map(|category| {
            Some(ContextPart {
                name: category["name"].as_str()?.to_string(),
                tokens: category["tokens"].as_u64().filter(|tokens| *tokens > 0)?,
            })
        })
        .collect();
    parts.sort_by_key(|part| std::cmp::Reverse(part.tokens));
    Ok(ContextParts { used, size, parts })
}

const USAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

fn pick_model(models: &[Model], id: &str) -> String {
    let stands_for = |m: &&Model| m.resolved.as_deref() == Some(id);
    models
        .iter()
        .filter(stands_for)
        .find(|m| m.value != "default")
        .or_else(|| models.iter().find(stands_for))
        .map_or_else(|| id.to_string(), |m| m.value.clone())
}

/// ported from claude-agent-sdk 0.2.190 _internal/transport/subprocess_cli.py connect and
/// _internal/query.py initialize, as the SDK client's `connect()` runs them
///
/// Difference, on purpose: the SDK refuses a `.cmd` CLI (`_reject_windows_batch_cli`); the Hub runs
/// it, as Rust's standard library escapes the arguments.
pub(super) async fn start(
    ctx: AgentCtx<'_>,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    let account = account_dir(ctx);
    let (session_id, history) = match &spec.resume {
        Some(id) => {
            if !valid_session_id(id) {
                return Err(DriverError::HistoryMissing);
            }
            let (account, cwd, id_owned) = (account.clone(), spec.cwd.clone(), id.clone());
            let transcript =
                tokio::task::spawn_blocking(move || read_history(&account, &cwd, &id_owned))
                    .await
                    .map_err(|e| {
                        DriverError::Protocol(format!("reading the session file failed: {e}"))
                    })??;
            (id.clone(), Some(transcript.items))
        }
        None => (uuid::Uuid::new_v4().to_string(), None),
    };
    let exe = ctx.env.find_cli(&Claude).ok_or(DriverError::CliNotFound)?;
    let launch = match spec.resume {
        Some(_) => Launch::Resume(&session_id),
        None => Launch::New(&session_id),
    };
    let mut cmd = Command::new(exe);
    cmd.args(args(launch, spec.agent_mcp.as_ref(), spec.plugins.as_ref()))
        .current_dir(&spec.cwd);
    let inherited: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let env = child_env(&inherited, ctx.dir, &spec.cwd);
    // Difference from the SDK, on purpose: its `options.env` wins over its own
    // `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_CODE_SDK_READS_SESSION_STATE`, and keeps a `CLAUDECODE`.
    // Here what the Hub sets and removes comes last, so that no variable moves the conversation to
    // another account or makes the CLI take itself to run inside another Claude Code.
    spec.variables.give_to(&mut cmd);
    for key in &env.remove {
        cmd.env_remove(key);
    }
    for (key, value) in &env.set {
        cmd.env(key, value);
    }
    let process = StdioProcess::spawn(cmd).map_err(|e| DriverError::Spawn(e.to_string()))?;
    let mut live = ClaudeLive::new(process, session_id.clone(), account, spec.cwd.clone());
    let mode = live.initialize().await?;
    let (model, usage) = live.starting_model().await;
    live.model = model;
    live.effort = live.starting_effort().await;
    let ready = SessionEvent::Ready {
        agent_session_id: session_id,
        models: live
            .models
            .iter()
            .map(|m| Choice {
                id: m.value.clone(),
                name: m.name.clone(),
            })
            .collect(),
        model: live.model.clone(),
        modes: MODES
            .iter()
            .map(|(id, name)| Choice {
                id: id.to_string(),
                name: name.to_string(),
            })
            .collect(),
        mode,
        efforts: live.efforts(),
        effort: live.effort.clone(),
    };
    live.queue.push_front(ready);
    if let Some((used, size)) = usage {
        live.queue.insert(1, SessionEvent::Usage { used, size });
    }
    if let Some(items) = history {
        live.queue.push_front(SessionEvent::History { items });
    }
    Ok(Box::new(live))
}

#[async_trait::async_trait]
impl LiveSession for ClaudeLive {
    fn agent_session_id(&self) -> &str {
        &self.session_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            self.flush().await;
            if let Some((title, by_user)) = self.new_title().await {
                return Some(SessionEvent::Title { title, by_user });
            }
            if let Some(event) = self.queue.pop_front() {
                if matches!(event, SessionEvent::TurnEnded(_)) {
                    self.read_title();
                }
                return Some(event);
            }
            if self.exited {
                return None;
            }
            match self.process.next_line_or_exit().await {
                LineOrExit::Line(line) => self.take_line(line),
                LineOrExit::Exited(info) => {
                    self.exited = true;
                    self.pending.clear();
                    return Some(SessionEvent::Exited {
                        reason: info.reason(),
                    });
                }
            }
        }
    }

    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query
    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        self.send_user(prompt, None).await?;
        self.in_turn = true;
        self.queue.push_back(SessionEvent::TurnStarted {});
        Ok(())
    }

    /// Claude Code queues the message itself, also while it compacts or waits for an answer.
    /// Whether it is read, and so opens a turn, is the CLI's to say: one taken back first never
    /// ends a turn.
    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        let uuid = uuid::Uuid::new_v4().to_string();
        self.send_user(prompt, Some(&uuid)).await?;
        self.unread.push_back(unread::Unread {
            uuid,
            prompt_id: prompt_id.to_string(),
            after_turn: !self.in_turn,
            stopped: false,
        });
        Ok(())
    }

    /// Not in claude-agent-sdk (0.2.205), whose Query.interrupt sends only the `subtype`: written
    /// from recordings of Claude Code 2.1.356. `background_tasks` moves what the turn waits for to
    /// the background; `interrupt` with `send_now` stops the step and starts on the unread prompts.
    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        if self.exited {
            return Err(DriverError::Exited);
        }
        if self.unread.is_empty() {
            let (reply, receiver) = tokio::sync::oneshot::channel();
            let _ = reply.send(Ok(()));
            return Ok(receiver);
        }
        self.close_requests().await?;
        if !force {
            let request = json!({"subtype": "background_tasks"});
            return self.send_pending(request, Pending::ToBackground).await;
        }
        let request = json!({"subtype": "interrupt", "send_now": true});
        let reply = self.send_pending(request, Pending::StopStep).await?;
        if self.step_stop == unread::StepStop::No {
            self.step_stop = unread::StepStop::Asked;
        }
        Ok(reply)
    }

    fn can_send_now(&self) -> bool {
        true
    }

    fn tells_settled(&self) -> bool {
        self.tells_state
    }

    /// Claude Code runs a user message `/compact` as its own command.
    ///
    /// ported from claude-agent-sdk 0.2.190 client.py ClaudeSDKClient.query
    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        match cmd {
            HubCommand::Compact { .. } => {
                let command = Prompt::from(command::text_of(cmd).as_str());
                self.send_user(&command, None).await?;
                self.in_turn = true;
                self.manual = Some(Manual::default());
                self.queue.push_back(SessionEvent::TurnStarted {});
                self.queue.push_back(SessionEvent::CompactStarted {
                    trigger: Trigger::Manual,
                });
                Ok(())
            }
        }
    }

    /// The CLI itself cancels the requests still waiting (`control_cancel_request`).
    ///
    /// ported from claude-agent-sdk 0.2.205 _internal/query.py Query.interrupt (the request; the
    /// wait for its answer is the caller's)
    ///
    /// Difference, on purpose: with prompts unread it adds `cancel_queued`, or Claude Code
    /// (2.1.356) would go on with them right after the Stop. Only then, because it also drops the
    /// notices of finished background work that the agent has not read yet.
    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        let mut request = json!({"subtype": "interrupt"});
        if !self.unread.is_empty() {
            request["cancel_queued"] = json!(true);
        }
        let reply = self.send_pending(request, Pending::Interrupt).await?;
        if self.in_turn {
            self.interrupted = true;
        }
        for prompt in &mut self.unread {
            prompt.stopped = true;
        }
        Ok(reply)
    }

    /// ported from claude-agent-sdk 0.2.193 _internal/query.py Query.stop_task (the request; the
    /// wait for its answer is the caller's, where the SDK's `_send_control_request` waits 60
    /// seconds itself)
    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        self.send_pending(
            json!({"subtype": "stop_task", "task_id": task_id}),
            Pending::StopTask,
        )
        .await
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        let Some(asked) = self.requests.get(request_id) else {
            return Err(DriverError::Protocol(format!(
                "no pending request {request_id}"
            )));
        };
        let response = control::answer_response(asked, &answer).map_err(DriverError::Protocol)?;
        let label = asked.request.answer_label(&answer);
        let line = control::success(&asked.request_id, response);
        self.process.send_line(&line).await?;
        self.requests.remove(request_id);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: request_id.to_string(),
            outcome: RequestOutcome::Answered,
            label: Some(label),
            by: None,
        });
        Ok(())
    }

    async fn refuse(
        &mut self,
        request_id: &str,
        words: &str,
        from: WordsFrom,
    ) -> Result<(), DriverError> {
        let Some(asked) = self.requests.get(request_id) else {
            return Err(DriverError::Protocol(format!(
                "no pending request {request_id}"
            )));
        };
        let line = control::success(&asked.request_id, control::refused(asked, words, from));
        self.process.send_line(&line).await?;
        self.requests.remove(request_id);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: request_id.to_string(),
            outcome: RequestOutcome::Answered,
            label: Some(REPLIED.to_string()),
            by: None,
        });
        Ok(())
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py Query.set_model (the request;
    /// the wait for its answer is the caller's)
    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        if self.models.is_empty() {
            return Err(DriverError::Rejected(format!(
                "{} doesn't support switching models",
                Claude.kind_name()
            )));
        }
        let owned = model.to_string();
        self.send_pending(json!({"subtype": "set_model", "model": model}), |reply| {
            Pending::Model(reply, owned)
        })
        .await
    }

    /// ported from claude-agent-sdk 0.2.190 _internal/query.py Query.set_permission_mode (the
    /// request; the wait for its answer is the caller's)
    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let owned = mode.to_string();
        let request = json!({"subtype": "set_permission_mode", "mode": mode});
        self.send_pending(request, |reply| Pending::Mode(reply, owned))
            .await
    }

    /// `apply_flag_settings` answers with success to any value, and one of the user's environment
    /// variables can hold the effort where it is: only the effort read back tells whether it was
    /// taken. Neither request is in claude-agent-sdk (0.2.205): their shapes are Claude Code
    /// 2.1.358's.
    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let owned = effort.to_string();
        let request = json!({
            "subtype": "apply_flag_settings",
            "settings": {"effortLevel": effort},
        });
        self.send_pending(request, |reply| Pending::Effort(reply, owned))
            .await
    }

    /// `rename_session` is not in claude-agent-sdk (0.2.193): its shape is Claude Code 2.1.346's.
    ///
    /// Difference, on purpose: the SDK renames by appending a `custom-title` line to the session's
    /// file. A running CLI writes the name it holds into the file again after each turn, so the old
    /// name would win.
    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        let request = json!({
            "subtype": "rename_session",
            "title": title,
            "source": "host",
            "session_id": self.session_id,
        });
        self.send_pending(request, Pending::Rename).await.map(Some)
    }

    /// ported from claude-agent-sdk 0.2.205 client.py get_context_usage (the request; the wait for
    /// its answer is the caller's)
    async fn context_parts(&mut self) -> Result<Option<ContextReply>, DriverError> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let request = json!({"subtype": "get_context_usage"});
        let id = self.send_request(request).await?;
        self.pending.insert(id, Pending::ContextParts(reply));
        Ok(Some(receiver))
    }

    async fn close(&mut self) {
        self.process.close_stdin();
    }

    fn kill(&mut self) {
        self.process.kill();
    }
}
