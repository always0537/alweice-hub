use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hub_agent_base::adapters::jsonrpc::{
    METHOD_NOT_FOUND, MessageOrExit, RpcClient, RpcError, RpcMessage,
};
use hub_agent_base::adapters::relative::relative_to;
use hub_agent_base::agent_mcp::{SERVER_NAME, TOOL_TIMEOUT};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, BackgroundItem, BackgroundKind, Choice, DriverError,
    HubCommand, LiveSession, PluginSwitches, Prompt, REPLIED, Reply, Request, RequestOutcome,
    SessionEvent, StartSpec, ToolKind, Trigger, TurnEnd, WordsFrom, valid_session_id,
};
use serde_json::{Value, json};

use super::background::Tracker;
use super::server::{call, handshake, spawn};
use super::{history, items, limits, requests};

#[cfg(test)]
mod tests;

const AUTO_MODE: &str = "auto";

const MODES: [(&str, &str); 3] = [
    ("read-only", "Read Only"),
    (AUTO_MODE, "Default"),
    ("full-access", "Full Access"),
];

pub(super) struct CodexLive {
    client: RpcClient,
    thread_id: String,
    cwd: PathBuf,
    extra_dirs: Vec<String>,
    /// Codex takes these with the next `turn/start` and keeps them for the turns after it.
    next_mode: Option<String>,
    next_model: Option<String>,
    next_effort: Option<String>,
    next_is_default: bool,
    mode: String,
    model: Option<String>,
    /// `None`: not set, so Codex works with the model's default.
    effort: Option<String>,
    sent_effort: Option<String>,
    model_efforts: HashMap<String, Efforts>,
    shown_model: Option<String>,
    shown_efforts: Vec<Choice>,
    shown_effort: Option<String>,
    queue: VecDeque<SessionEvent>,
    outbox: VecDeque<Out>,
    pending: HashMap<u64, Waiting>,
    tracker: Tracker,
    background: Vec<BackgroundItem>,
    running: bool,
    turn: Option<String>,
    interrupt_due: Option<ReplySender>,
    interrupts: u32,
    plans: (String, u32),
    thinking: Option<(String, i64)>,
    title: Option<String>,
    compaction: Compaction,
    requests: Vec<Asked>,
    unread: VecDeque<Unread>,
    /// By item id: a file change approval does not name its files.
    file_changes: HashMap<String, Vec<String>>,
    exited: bool,
}

struct Efforts {
    choices: Vec<Choice>,
    default: Option<String>,
}

#[derive(Default)]
struct Compaction {
    sent: bool,
    turn: Option<String>,
    ended: bool,
    auto: bool,
}

impl Compaction {
    fn is_running(&self) -> bool {
        self.sent || self.turn.is_some() || self.auto
    }
}

struct Unread {
    prompt_id: String,
    prompt: Prompt,
    state: Handed,
}

#[derive(PartialEq, Eq)]
enum Handed {
    Kept,
    Steered {
        turn: String,
    },
    Accepted,
    /// Codex can say the turn is over before it sends `turn/completed`.
    TurnOver,
    Opens,
}

const COMPACTION: &str = "contextCompaction";

struct Asked {
    /// A number or a string, sent back as it is.
    rpc_id: Value,
    method: String,
    params: Value,
    request: Request,
}

fn request_id(id: &Value) -> String {
    match id {
        Value::String(id) => format!("c{id}"),
        other => format!("c{other}"),
    }
}

fn answer_label(request: &Request, answer: &Answer) -> String {
    match answer {
        Answer::Option { option_id } => request
            .options
            .iter()
            .find(|option| option.id == *option_id)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| option_id.clone()),
        Answer::Answers { answers, own } => request
            .questions
            .iter()
            .map(|question| {
                let labels: Vec<&str> = answers
                    .get(&question.id)
                    .into_iter()
                    .flatten()
                    .map(|id| {
                        question
                            .options
                            .iter()
                            .find(|option| option.id == *id)
                            .map_or(id.as_str(), |option| option.label.as_str())
                    })
                    .chain(own.get(&question.id).map(String::as_str))
                    .collect();
                labels.join(", ")
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

enum Out {
    Line(Value),
    Request {
        method: &'static str,
        params: Value,
        waiting: Waiting,
    },
}

type ReplySender = tokio::sync::oneshot::Sender<Result<(), DriverError>>;

/// `cancel` and the legacy `abort` end the agent's turn; a question has no way to refuse it.
fn refusal(method: &str, params: &Value) -> Option<Value> {
    let option = |id: &str| Answer::Option {
        option_id: id.to_string(),
    };
    match method {
        // Codex takes `decline` even when `availableDecisions` leaves it out; `to_result` would
        // send `cancel` then.
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            Some(json!({"decision": "decline"}))
        }
        "execCommandApproval" | "applyPatchApproval" => Some(json!({"decision": "denied"})),
        "mcpServer/elicitation/request" => {
            Some(requests::to_result(method, params, &option("decline")))
        }
        "item/permissions/requestApproval" => {
            Some(requests::to_result(method, params, &option("deny")))
        }
        _ => None,
    }
}

enum Waiting {
    TurnStart {
        switches: Switches,
        prompt_id: Option<String>,
    },
    Steer {
        prompt_id: String,
        turn: String,
    },
    Compact,
    /// Codex leaves the commands of an interrupted turn running.
    Interrupt {
        reply: Option<ReplySender>,
        thread: String,
        items: Vec<String>,
    },
    List {
        reply: Option<ReplySender>,
        thread: String,
        item: String,
    },
    Terminate {
        reply: Option<ReplySender>,
        item: String,
    },
    Rename {
        reply: ReplySender,
    },
}

struct Switches {
    mode: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

/// What Codex answers `turn/interrupt` with when the turn has already ended.
const INVALID_REQUEST: i64 = -32600;

/// What Codex answers `turn/steer` with when the turn has ended; its code is the one of every
/// other refusal, so only the text tells.
const NO_TURN_TO_STEER: &str = "no active turn to steer";

const NOT_READ: &str = "Codex ended the turn before reading this";

const NOT_STOPPED: &str = "Codex didn't stop the command";

fn answer_reply(reply: Option<ReplySender>, result: Result<(), DriverError>) {
    if let Some(reply) = reply {
        let _ = reply.send(result);
    }
}

/// Codex refuses a permission profile together with a sandbox policy, and a profile cannot add
/// writable folders.
fn mode_policies(mode: &str, extra_dirs: &[String]) -> Option<(&'static str, Value)> {
    Some(match mode {
        "read-only" => (
            "on-request",
            json!({"type": "readOnly", "networkAccess": false}),
        ),
        AUTO_MODE => (
            "on-request",
            json!({
                "type": "workspaceWrite",
                "writableRoots": extra_dirs,
                "networkAccess": false,
                "excludeTmpdirEnvVar": false,
                "excludeSlashTmp": false,
            }),
        ),
        "full-access" => ("never", json!({"type": "dangerFullAccess"})),
        _ => return None,
    })
}

fn done() -> Reply {
    let (reply, receiver) = tokio::sync::oneshot::channel();
    let _ = reply.send(Ok(()));
    receiver
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn turn_end(params: &Value) -> TurnEnd {
    match str_at(params, "/turn/status") {
        Some("interrupted") => TurnEnd::Interrupted,
        Some("failed") => TurnEnd::Error {
            message: str_at(params, "/turn/error/message")
                .unwrap_or("turn failed")
                .to_string(),
        },
        _ => TurnEnd::Done,
    }
}

impl CodexLive {
    fn new(
        client: RpcClient,
        thread_id: String,
        cwd: &Path,
        extra_dirs: Vec<String>,
        model: Option<String>,
        effort: Option<String>,
    ) -> CodexLive {
        CodexLive {
            client,
            thread_id,
            cwd: cwd.to_path_buf(),
            extra_dirs,
            next_mode: None,
            next_model: None,
            next_effort: None,
            next_is_default: false,
            mode: AUTO_MODE.to_string(),
            shown_model: model.clone(),
            model,
            effort,
            sent_effort: None,
            model_efforts: HashMap::new(),
            shown_efforts: Vec::new(),
            shown_effort: None,
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
            pending: HashMap::new(),
            tracker: Tracker::default(),
            background: Vec::new(),
            running: false,
            turn: None,
            interrupt_due: None,
            interrupts: 0,
            plans: (String::new(), 0),
            thinking: None,
            title: None,
            compaction: Compaction::default(),
            requests: Vec::new(),
            unread: VecDeque::new(),
            file_changes: HashMap::new(),
            exited: false,
        }
    }

    /// An item leaves the outbox before its write: a `next_event` cancelled during a write cannot
    /// tell whether the line went out (on Windows the write goes on without it).
    async fn flush(&mut self) -> Result<(), DriverError> {
        while let Some(out) = self.outbox.pop_front() {
            let sent = match out {
                Out::Line(line) => self.client.process().send_line(&line).await,
                Out::Request {
                    method,
                    params,
                    waiting,
                } => {
                    self.pending.insert(self.client.next_id(), waiting);
                    self.client.request(method, params).await.map(|_| ())
                }
            };
            if let Err(e) = sent {
                self.outbox.clear();
                return Err(e);
            }
        }
        Ok(())
    }

    fn asked_at(&self, request_id: &str) -> Result<usize, DriverError> {
        self.requests
            .iter()
            .position(|asked| asked.request.request_id == request_id)
            .ok_or_else(|| DriverError::Protocol(format!("no pending request {request_id}")))
    }

    async fn respond(
        &mut self,
        at: usize,
        result: Value,
        label: String,
    ) -> Result<(), DriverError> {
        let rpc_id = self.requests[at].rpc_id.clone();
        let _ = self.flush().await;
        self.client.respond(&rpc_id, result).await?;
        let asked = self.requests.remove(at);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: asked.request.request_id,
            outcome: RequestOutcome::Answered,
            label: Some(label),
            by: None,
        });
        Ok(())
    }

    fn send_later(&mut self, method: &'static str, params: Value, waiting: Waiting) {
        self.outbox.push_back(Out::Request {
            method,
            params,
            waiting,
        });
    }

    fn turn_params(&mut self, prompt: &Prompt) -> (Value, Switches) {
        let mut params = json!({
            "threadId": self.thread_id,
            "input": input_of(prompt),
        });
        let mode = self.next_mode.take();
        if let Some((approval, sandbox)) = mode
            .as_deref()
            .and_then(|mode| mode_policies(mode, &self.extra_dirs))
        {
            params["approvalPolicy"] = json!(approval);
            params["sandboxPolicy"] = sandbox;
        }
        let model = self.next_model.take();
        if let Some(model) = &model {
            params["model"] = json!(model);
        }
        let effort = self.next_effort.take();
        if let Some(effort) = &effort {
            params["effort"] = json!(effort);
        }
        self.sent_effort = effort.clone();
        let switches = Switches {
            mode,
            model,
            effort,
        };
        (params, switches)
    }

    fn efforts_of(&self, model: Option<&str>) -> Vec<Choice> {
        model
            .and_then(|model| self.model_efforts.get(model))
            .map(|efforts| efforts.choices.clone())
            .unwrap_or_default()
    }

    fn default_effort(&self, model: Option<&String>) -> Option<String> {
        self.model_efforts.get(model?)?.default.clone()
    }

    fn show_effort(&mut self, effort: Option<String>) {
        let efforts = self.efforts_of(self.shown_model.as_deref());
        let effort = effort.filter(|_| !efforts.is_empty());
        if self.shown_efforts != efforts || self.shown_effort != effort {
            self.shown_efforts = efforts.clone();
            self.shown_effort = effort.clone();
            self.queue
                .push_back(SessionEvent::EffortChanged { efforts, effort });
        }
    }

    /// Codex takes any effort in `turn/start`; one the model does not have fails the turn. It keeps
    /// an effort it was sent, for every model, and nothing clears it (0.180.0).
    fn fit_effort(&mut self, effort: Option<String>) {
        let default = self.default_effort(self.shown_model.as_ref());
        let set = [&self.next_effort, &self.sent_effort, &self.effort];
        if set.iter().all(|effort| effort.is_none()) {
            self.show_effort(default);
            return;
        }
        let efforts = self.efforts_of(self.shown_model.as_deref());
        if efforts
            .iter()
            .any(|choice| Some(&choice.id) == effort.as_ref())
        {
            self.show_effort(effort);
            return;
        }
        self.next_effort = default.clone();
        self.next_is_default = true;
        self.show_effort(default);
    }

    fn send_kept(&mut self) {
        if self.is_stopping() {
            return;
        }
        // Codex refuses to steer a compaction's turn.
        if self.compaction.is_running() {
            return;
        }
        if !self.running {
            if let Some(first) = self.unread.front_mut()
                && first.state == Handed::Kept
            {
                first.state = Handed::Opens;
                let (prompt_id, prompt) = (first.prompt_id.clone(), first.prompt.clone());
                let (mut params, switches) = self.turn_params(&prompt);
                params["clientUserMessageId"] = json!(prompt_id);
                self.send_later(
                    "turn/start",
                    params,
                    Waiting::TurnStart {
                        switches,
                        prompt_id: Some(prompt_id),
                    },
                );
                self.running = true;
            }
            return;
        }
        let Some(turn) = &self.turn else {
            return;
        };
        for message in &mut self.unread {
            match &message.state {
                Handed::Kept => {}
                Handed::Steered { turn: to } if to != turn => return,
                Handed::TurnOver => return,
                Handed::Steered { .. } | Handed::Accepted | Handed::Opens => continue,
            }
            message.state = Handed::Steered { turn: turn.clone() };
            self.outbox.push_back(Out::Request {
                method: "turn/steer",
                params: json!({
                    "threadId": self.thread_id,
                    "expectedTurnId": turn,
                    "clientUserMessageId": message.prompt_id,
                    "input": input_of(&message.prompt),
                }),
                waiting: Waiting::Steer {
                    prompt_id: message.prompt_id.clone(),
                    turn: turn.clone(),
                },
            });
        }
    }

    fn steered(&mut self, prompt_id: &str, turn: &str, result: Result<Value, RpcError>) {
        let ended = self.turn.as_deref() != Some(turn);
        let Some(message) = self.unread.iter_mut().find(|m| m.prompt_id == prompt_id) else {
            return;
        };
        match result {
            Ok(_) if ended => self.drop_message(prompt_id, Some(NOT_READ.to_string())),
            Ok(_) => message.state = Handed::Accepted,
            Err(_) if ended => message.state = Handed::Kept,
            Err(e) if e.message == NO_TURN_TO_STEER => message.state = Handed::TurnOver,
            Err(e) => self.drop_message(prompt_id, Some(e.message)),
        }
        self.send_kept();
    }

    fn drop_message(&mut self, prompt_id: &str, reason: Option<String>) {
        if let Some(at) = self.unread.iter().position(|m| m.prompt_id == prompt_id) {
            self.unread.remove(at);
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: prompt_id.to_string(),
                reason,
            });
        }
    }

    /// Codex does not read a message it had accepted after the turn was interrupted.
    fn drop_unread(&mut self) {
        for message in std::mem::take(&mut self.unread) {
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: message.prompt_id,
                reason: None,
            });
        }
    }

    fn is_stopping(&self) -> bool {
        self.interrupts > 0 || self.interrupt_due.is_some()
    }

    fn message_read(&mut self, client_id: &str) {
        if let Some(at) = self.unread.iter().position(|m| m.prompt_id == client_id)
            && let Some(message) = self.unread.remove(at)
        {
            self.queue.push_back(SessionEvent::PromptTaken {
                prompt_id: message.prompt_id,
                mid_turn: message.state != Handed::Opens,
            });
        }
    }

    fn drop_accepted(&mut self) {
        for message in std::mem::take(&mut self.unread) {
            match message.state {
                Handed::Accepted | Handed::Opens => {
                    self.queue.push_back(SessionEvent::PromptDropped {
                        prompt_id: message.prompt_id,
                        reason: Some(NOT_READ.to_string()),
                    });
                }
                Handed::TurnOver => self.unread.push_back(Unread {
                    state: Handed::Kept,
                    ..message
                }),
                Handed::Kept | Handed::Steered { .. } => self.unread.push_back(message),
            }
        }
    }

    fn background_changed(&mut self) {
        let items = self.tracker.items();
        if items != self.background {
            self.background = items.clone();
            self.queue.push_back(SessionEvent::Background { items });
        }
    }

    fn stop_command(&mut self, thread: &str, item: &str, reply: Option<ReplySender>) {
        match self.tracker.process_id(item) {
            Some(process) => self.send_later(
                "thread/backgroundTerminals/terminate",
                json!({"threadId": thread, "processId": process}),
                Waiting::Terminate {
                    reply,
                    item: item.to_string(),
                },
            ),
            None => self.send_later(
                "thread/backgroundTerminals/list",
                json!({"threadId": thread}),
                Waiting::List {
                    reply,
                    thread: thread.to_string(),
                    item: item.to_string(),
                },
            ),
        }
    }

    fn not_stopped(&mut self, item: &str, reply: Option<ReplySender>, why: String) {
        self.tracker.stop_failed(item);
        self.background_changed();
        answer_reply(reply, Err(DriverError::Rejected(why)));
    }

    /// Left unanswered, Codex waits for good.
    fn refuse(&mut self, id: Value) {
        self.outbox.push_back(Out::Line(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": METHOD_NOT_FOUND, "message": "Method not found"},
        })));
    }

    fn take(&mut self, message: RpcMessage) {
        match message {
            RpcMessage::Response { id, result } => {
                if let Some(waiting) = self.pending.remove(&id) {
                    self.responded(waiting, result);
                }
            }
            RpcMessage::Request { id, method, params } => self.ask(id, method, params),
            // Sent for a request Codex took back and for one already answered, of any thread.
            RpcMessage::Notification { method, params } if method == "serverRequest/resolved" => {
                if let Some(id) = params.get("requestId") {
                    self.withdrawn(&request_id(id));
                }
            }
            RpcMessage::Notification { method, params } => {
                match params.get("threadId").and_then(Value::as_str) {
                    Some(thread) if thread == self.thread_id => self.own(&method, &params),
                    Some(thread) => {
                        let thread = thread.to_string();
                        self.child(&thread, &method, &params);
                    }
                    None => self.account(&method, &params),
                }
            }
        }
    }

    fn ask(&mut self, rpc_id: Value, method: String, params: Value) {
        let thread = params.get("threadId").and_then(Value::as_str);
        let prefix = thread
            .and_then(|thread| self.tracker.agent_path(thread))
            .map(|path| format!("{path}: "))
            .unwrap_or_default();
        let files = str_at(&params, "/itemId").and_then(|item| self.file_changes.get(item));
        let request_id = request_id(&rpc_id);
        let Some(request) = requests::to_request(
            &request_id,
            &method,
            &params,
            &prefix,
            files.map(Vec::as_slice),
        ) else {
            self.refuse(rpc_id);
            return;
        };
        self.queue.push_back(SessionEvent::Request(request.clone()));
        self.requests.push(Asked {
            rpc_id,
            method,
            params,
            request,
        });
    }

    fn withdrawn(&mut self, request_id: &str) {
        if let Some(at) = self
            .requests
            .iter()
            .position(|asked| asked.request.request_id == request_id)
        {
            self.requests.remove(at);
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: request_id.to_string(),
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
    }

    fn responded(&mut self, waiting: Waiting, result: Result<Value, RpcError>) {
        match waiting {
            Waiting::TurnStart {
                switches,
                prompt_id,
            } => {
                self.sent_effort = None;
                let Err(e) = result else {
                    if let Some(mode) = switches.mode {
                        self.mode = mode;
                    }
                    if switches.model.is_some() {
                        self.model = switches.model;
                    }
                    if switches.effort.is_some() {
                        self.effort = switches.effort;
                    }
                    return;
                };
                self.switch_refused(&switches);
                // Codex sends no `turn/started` for a turn it refused.
                let stopped = self.turn_refused();
                self.queue.push_back(SessionEvent::TurnStarted {});
                if let Some(prompt_id) = prompt_id {
                    self.drop_message(&prompt_id, Some(e.message.clone()));
                }
                if stopped {
                    self.drop_unread();
                }
                self.turn_ended(TurnEnd::Error { message: e.message });
                self.send_kept();
            }
            Waiting::Steer { prompt_id, turn } => self.steered(&prompt_id, &turn, result),
            Waiting::Compact => {
                if let Err(e) = result {
                    let stopped = self.turn_refused();
                    self.compaction.sent = false;
                    self.queue.extend([
                        SessionEvent::TurnStarted {},
                        SessionEvent::CompactStarted {
                            trigger: Trigger::Manual,
                        },
                        SessionEvent::CompactEnded { ok: false },
                    ]);
                    if stopped {
                        self.drop_unread();
                    }
                    self.turn_ended(TurnEnd::Error { message: e.message });
                    self.send_kept();
                }
            }
            Waiting::Interrupt {
                reply,
                thread,
                items,
            } => match result {
                Ok(_)
                | Err(RpcError {
                    code: INVALID_REQUEST,
                    ..
                }) => {
                    answer_reply(reply, Ok(()));
                    for item in items {
                        self.stop_command(&thread, &item, None);
                    }
                }
                Err(e) => {
                    for item in &items {
                        self.tracker.stop_failed(item);
                    }
                    self.background_changed();
                    answer_reply(reply, Err(DriverError::Rejected(e.message)));
                    if thread == self.thread_id {
                        self.interrupts = self.interrupts.saturating_sub(1);
                        self.send_kept();
                    }
                }
            },
            Waiting::List {
                reply,
                thread,
                item,
            } => {
                let process = result.as_ref().ok().and_then(|list| {
                    list.get("data")?
                        .as_array()?
                        .iter()
                        .find(|entry| str_at(entry, "/itemId") == Some(item.as_str()))
                        .and_then(|entry| str_at(entry, "/processId"))
                        .map(str::to_string)
                });
                match (result, process) {
                    (_, Some(process)) => self.send_later(
                        "thread/backgroundTerminals/terminate",
                        json!({"threadId": thread, "processId": process}),
                        Waiting::Terminate { reply, item },
                    ),
                    (Err(e), None) => self.not_stopped(&item, reply, e.message),
                    (Ok(_), None) => self.not_stopped(&item, reply, NOT_STOPPED.to_string()),
                }
            }
            Waiting::Terminate { reply, item } => match result {
                Ok(result) if result.get("terminated") == Some(&Value::Bool(true)) => {
                    answer_reply(reply, Ok(()));
                }
                Ok(_) => self.not_stopped(&item, reply, NOT_STOPPED.to_string()),
                Err(e) => self.not_stopped(&item, reply, e.message),
            },
            // Codex sends `thread/name/updated` next, which brings the new name.
            Waiting::Rename { reply } => answer_reply(
                Some(reply),
                result
                    .map(|_| ())
                    .map_err(|e| DriverError::Rejected(e.message)),
            ),
        }
    }

    fn account(&mut self, method: &str, params: &Value) {
        if method == "account/rateLimits/updated" {
            let windows = limits::windows(params);
            if !windows.is_empty() {
                let extra = limits::extra(params);
                self.queue.push_back(SessionEvent::Quota { windows, extra });
            }
        }
    }

    fn child(&mut self, thread: &str, method: &str, params: &Value) {
        match method {
            "turn/started" => {
                if let Some(turn) = str_at(params, "/turn/id") {
                    self.tracker.child_turn_started(thread, turn, now_ms());
                    self.background_changed();
                }
            }
            "turn/completed" => {
                self.tracker.child_turn_completed(thread);
                self.background_changed();
            }
            "item/started" => self.item_started(thread, params),
            "item/completed" => self.item_completed(thread, params),
            _ => {}
        }
    }

    fn item_started(&mut self, thread: &str, params: &Value) {
        let Some(item) = params.get("item") else {
            return;
        };
        let turn = str_at(params, "/turnId").unwrap_or_default();
        self.tracker.item_started(thread, turn, item, now_ms());
        self.background_changed();
        if str_at(item, "/type") == Some("fileChange")
            && let Some(id) = str_at(item, "/id")
        {
            let cwd = self.cwd.to_string_lossy();
            let files = item
                .get("changes")
                .and_then(Value::as_array)
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|change| str_at(change, "/path"))
                        .map(|path| relative_to(path, &cwd).unwrap_or_else(|| path.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            self.file_changes.insert(id.to_string(), files);
        }
    }

    fn item_completed(&mut self, thread: &str, params: &Value) {
        let Some(item) = params.get("item") else {
            return;
        };
        self.tracker.item_completed(thread, item);
        self.background_changed();
        if let Some(id) = str_at(item, "/id") {
            self.file_changes.remove(id);
        }
    }

    fn own(&mut self, method: &str, params: &Value) {
        match method {
            "turn/started" => {
                let turn = str_at(params, "/turn/id").unwrap_or_default().to_string();
                self.tracker.turn_started(&turn);
                self.background_changed();
                // The response to `thread/compact/start` carries no turn id: the next turn is it.
                if std::mem::take(&mut self.compaction.sent) {
                    self.compaction.turn = Some(turn.clone());
                    self.compaction.ended = false;
                }
                self.running = true;
                self.turn = Some(turn);
                self.queue.push_back(SessionEvent::TurnStarted {});
                if let Some(reply) = self.interrupt_due.take() {
                    self.begin_interrupt(reply);
                }
                self.send_kept();
            }
            "turn/completed" => {
                let turn = str_at(params, "/turn/id").unwrap_or_default();
                self.tracker.turn_completed(turn);
                self.background_changed();
                self.running = false;
                self.turn = None;
                self.compaction.auto = false;
                let stopping = self.is_stopping();
                self.interrupts = 0;
                answer_reply(self.interrupt_due.take(), Ok(()));
                let end = turn_end(params);
                if self.compaction.turn.as_deref() == Some(turn) {
                    self.compaction.turn = None;
                    // A compaction turn can complete without a compaction item, its work done.
                    if !self.compaction.ended {
                        self.queue.push_back(SessionEvent::CompactEnded {
                            ok: end == TurnEnd::Done,
                        });
                    }
                }
                // A turn may end by itself just before the Stop reaches it.
                if stopping || end == TurnEnd::Interrupted {
                    self.drop_unread();
                } else {
                    self.drop_accepted();
                }
                self.turn_ended(end);
                self.send_kept();
            }
            "item/started" => {
                self.item_started(&self.thread_id.clone(), params);
                let Some(item) = params.get("item") else {
                    return;
                };
                if str_at(item, "/type") == Some(COMPACTION) {
                    let trigger = if self.in_compaction(params) {
                        Trigger::Manual
                    } else {
                        self.compaction.auto = true;
                        Trigger::Auto
                    };
                    self.queue
                        .push_back(SessionEvent::CompactStarted { trigger });
                } else if str_at(item, "/type") == Some("userMessage") {
                    if let Some(client_id) = str_at(item, "/clientId") {
                        self.message_read(client_id);
                    }
                } else if let Some(event) = items::tool_call(item, &self.cwd) {
                    self.queue.push_back(event);
                }
            }
            "item/completed" => {
                self.item_completed(&self.thread_id.clone(), params);
                let Some(item) = params.get("item") else {
                    return;
                };
                if str_at(item, "/type") == Some(COMPACTION) {
                    if self.in_compaction(params) {
                        self.compaction.ended = true;
                    }
                    self.compaction.auto = false;
                    self.queue
                        .push_back(SessionEvent::CompactEnded { ok: true });
                    self.send_kept();
                } else if str_at(item, "/type") == Some("plan") {
                    if let (Some(id), Some(text)) = (str_at(item, "/id"), str_at(item, "/text")) {
                        self.queue.push_back(SessionEvent::Text {
                            message_id: id.to_string(),
                            delta: text.to_string(),
                        });
                    }
                } else if let Some(event) = items::tool_result(item, &self.cwd) {
                    self.queue.push_back(event);
                }
            }
            "item/agentMessage/delta" => {
                if let (Some(id), Some(delta)) =
                    (str_at(params, "/itemId"), str_at(params, "/delta"))
                {
                    self.queue.push_back(SessionEvent::Text {
                        message_id: id.to_string(),
                        delta: delta.to_string(),
                    });
                }
            }
            "item/reasoning/summaryTextDelta" => self.thinking(params),
            "turn/plan/updated" => self.plan(params),
            "thread/tokenUsage/updated" => {
                let used = params
                    .pointer("/tokenUsage/last/totalTokens")
                    .and_then(Value::as_u64);
                let size = params
                    .pointer("/tokenUsage/modelContextWindow")
                    .and_then(Value::as_u64);
                if let (Some(used), Some(size)) = (used, size)
                    && size > 0
                {
                    self.queue.push_back(SessionEvent::Usage { used, size });
                }
            }
            // Codex never names a conversation itself: a name is the user's.
            "thread/name/updated" => {
                if let Some(title) = str_at(params, "/threadName")
                    && !title.is_empty()
                    && self.title.as_deref() != Some(title)
                {
                    self.title = Some(title.to_string());
                    self.queue.push_back(SessionEvent::Title {
                        title: title.to_string(),
                        by_user: true,
                    });
                }
            }
            _ => {}
        }
    }

    /// Codex keeps the settings it had when it refuses a `turn/start`.
    fn switch_refused(&mut self, switches: &Switches) {
        if switches.mode.is_some() && self.next_mode.is_none() {
            self.queue.push_back(SessionEvent::ModeChanged {
                mode: self.mode.clone(),
            });
        }
        if switches.model.is_some()
            && self.next_model.is_none()
            && let Some(model) = &self.model
        {
            self.shown_model = Some(model.clone());
            self.queue.push_back(SessionEvent::ModelChanged {
                model: model.clone(),
            });
        }
        if switches.model.is_some() || switches.effort.is_some() {
            if self.next_is_default {
                self.next_effort = None;
            }
            if self.next_model.is_none() && self.next_effort.is_none() {
                let default = self.default_effort(self.model.as_ref());
                self.show_effort(self.effort.clone().or(default));
            } else {
                let effort = self.next_effort.clone().or_else(|| self.effort.clone());
                self.fit_effort(effort);
            }
        }
    }

    /// A child's request left open would keep its subagent waiting for good.
    fn turn_ended(&mut self, end: TurnEnd) {
        let (own, children): (Vec<Asked>, Vec<Asked>) = std::mem::take(&mut self.requests)
            .into_iter()
            .partition(|asked| self.is_own(&asked.params));
        self.requests = own;
        for asked in children {
            if let Some(result) = refusal(&asked.method, &asked.params) {
                self.outbox.push_back(Out::Line(json!({
                    "jsonrpc": "2.0",
                    "id": asked.rpc_id,
                    "result": result,
                })));
            }
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: asked.request.request_id,
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
        self.queue.push_back(SessionEvent::TurnEnded(end));
    }

    fn is_own(&self, params: &Value) -> bool {
        str_at(params, "/threadId").is_none_or(|thread| thread == self.thread_id)
    }

    fn turn_refused(&mut self) -> bool {
        self.running = false;
        let stop = self.interrupt_due.take();
        let stopped = stop.is_some();
        answer_reply(stop, Ok(()));
        stopped
    }

    /// Codex takes back a waiting question itself. A `cancel` for a subagent's request would end
    /// the subagent's turn too.
    fn begin_interrupt(&mut self, reply: ReplySender) {
        let (own, children): (Vec<Asked>, Vec<Asked>) = std::mem::take(&mut self.requests)
            .into_iter()
            .partition(|asked| self.is_own(&asked.params));
        self.requests = children;
        for asked in own {
            if let Some(result) = requests::on_interrupt(&asked.method, &asked.params) {
                self.outbox.push_back(Out::Line(json!({
                    "jsonrpc": "2.0",
                    "id": asked.rpc_id,
                    "result": result,
                })));
            }
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: asked.request.request_id,
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
        let turn = self.turn.clone().unwrap_or_default();
        let items = self.tracker.mark_stopping(&self.thread_id, &turn);
        self.interrupts += 1;
        self.send_later(
            "turn/interrupt",
            json!({"threadId": self.thread_id, "turnId": turn}),
            Waiting::Interrupt {
                reply: Some(reply),
                thread: self.thread_id.clone(),
                items,
            },
        );
    }

    fn in_compaction(&self, params: &Value) -> bool {
        self.compaction.turn.is_some()
            && self.compaction.turn.as_deref() == str_at(params, "/turnId")
    }

    /// Codex splits a summary into parts with no break between them.
    fn thinking(&mut self, params: &Value) {
        let (Some(id), Some(delta)) = (str_at(params, "/itemId"), str_at(params, "/delta")) else {
            return;
        };
        if delta.is_empty() {
            return;
        }
        let part = params
            .get("summaryIndex")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        let new_part =
            matches!(&self.thinking, Some((last, index)) if last == id && *index != part);
        self.thinking = Some((id.to_string(), part));
        let delta = if new_part {
            format!("\n{delta}")
        } else {
            delta.to_string()
        };
        self.queue.push_back(SessionEvent::Thinking {
            message_id: id.to_string(),
            delta,
        });
    }

    fn plan(&mut self, params: &Value) {
        let turn = str_at(params, "/turnId").unwrap_or_default();
        if self.plans.0 != turn {
            self.plans = (turn.to_string(), 0);
        }
        self.plans.1 += 1;
        let id = format!("plan-{turn}-{}", self.plans.1);
        let steps: Vec<(String, String)> = params
            .get("plan")
            .and_then(Value::as_array)
            .map(|plan| {
                plan.iter()
                    .map(|step| {
                        let field = |key: &str| str_at(step, key).unwrap_or_default().to_string();
                        (field("/step"), field("/status"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.queue.push_back(SessionEvent::ToolCall {
            tool_call_id: id.clone(),
            title: "Update to-dos".to_string(),
            kind: Some(ToolKind::Todos),
            target: None,
            input: None,
            diff: None,
            todos: Some(items::todos(&steps)),
            picture: None,
            truncated: false,
        });
        self.queue
            .push_back(SessionEvent::plain_tool_result(id, true));
    }
}

/// Codex keeps the approval policy of a resumed thread but not its sandbox: without these it
/// would run read-only. `-c plugins."<id>".enabled=…` on the command line of
/// `codex app-server` has no effect (0.180.0).
fn thread_params(
    cwd: &Path,
    mcp: Option<&AgentMcpSpec>,
    plugins: Option<&PluginSwitches>,
) -> Value {
    let mut params = json!({
        "cwd": cwd.to_string_lossy(),
        "approvalPolicy": "on-request",
        "sandbox": "workspace-write",
        "approvalsReviewer": "user",
        "config": {"model_reasoning_summary": "detailed"},
    });
    if let Some(mcp) = mcp {
        params["developerInstructions"] = json!(mcp.guide_text);
        // The key rides on stdin, never on the command line or in config.toml.
        let mut server = json!({
            "url": mcp.mcp_url,
            "http_headers": {"Authorization": format!("Bearer {}", mcp.key)},
            "tool_timeout_sec": TOOL_TIMEOUT.as_secs(),
        });
        if mcp.allow_all {
            server["default_tools_approval_mode"] = json!("approve");
        } else {
            let tools = mcp.auto_allow.iter();
            server["default_tools_approval_mode"] = json!("prompt");
            server["tools"] = tools
                .map(|tool| (tool.clone(), json!({"approval_mode": "approve"})))
                .collect();
        }
        params["config"]["mcp_servers"] = json!({ SERVER_NAME: server });
        params["config"]["sandbox_workspace_write"] =
            json!({"writable_roots": extra_dirs(Some(mcp))});
    }
    if let Some(plugins) = plugins.filter(|plugins| !plugins.switches.is_empty()) {
        params["config"]["plugins"] = plugins
            .by_id()
            .map(|(id, on)| (id, json!({"enabled": on})))
            .collect();
    }
    params
}

/// Codex keeps only the path of a `localImage`, so a picture goes as its content.
fn input_of(prompt: &Prompt) -> Vec<Value> {
    let mut input: Vec<Value> = prompt
        .pictures
        .iter()
        .map(|picture| {
            let url = format!("data:{};base64,{}", picture.media_type, picture.base64);
            json!({"type": "image", "url": url})
        })
        .collect();
    if input.is_empty() || !prompt.text.is_empty() {
        input.push(json!({"type": "text", "text": prompt.text, "text_elements": []}));
    }
    input
}

fn extra_dirs(mcp: Option<&AgentMcpSpec>) -> Vec<String> {
    mcp.map(|mcp| {
        mcp.extra_dirs
            .iter()
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect()
    })
    .unwrap_or_default()
}

/// On Windows without the sandbox the user sets up once, a thread starts but every command
/// fails 15 to 28 seconds later with nothing shown.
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

/// A hidden model may be the one in use.
fn model_efforts(list: Option<&Value>) -> HashMap<String, Efforts> {
    let models = list
        .and_then(|list| list.get("data"))
        .and_then(Value::as_array);
    models
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let choices: Vec<Choice> = model
                .get("supportedReasoningEfforts")?
                .as_array()?
                .iter()
                .filter_map(|effort| str_at(effort, "/reasoningEffort"))
                .map(Choice::effort)
                .collect();
            let default = str_at(model, "/defaultReasoningEffort")
                .filter(|default| choices.iter().any(|choice| choice.id == *default))
                .map(str::to_string);
            Some((
                str_at(model, "/id")?.to_string(),
                Efforts { choices, default },
            ))
        })
        .collect()
}

/// `model/list` may leave out a model set in the user's config.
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

pub(super) async fn start(
    ctx: AgentCtx<'_>,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    if let Some(id) = &spec.resume
        && !valid_session_id(id)
    {
        return Err(DriverError::HistoryMissing);
    }
    let mut client = spawn(ctx, &spec.cwd, &spec.variables)?;
    let initialize = handshake(&mut client).await?;
    check_sandbox(&mut client, &initialize).await?;
    let mut params = thread_params(&spec.cwd, spec.agent_mcp.as_ref(), spec.plugins.as_ref());
    let method = match &spec.resume {
        None => "thread/start",
        Some(id) => {
            params["threadId"] = json!(id);
            "thread/resume"
        }
    };
    let result = call(&mut client, method, params).await?;
    let thread = &result["thread"];
    let Some(thread_id) = thread
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_session_id(id))
    else {
        return Err(DriverError::Protocol(format!(
            "{method} response has no thread id"
        )));
    };
    let extra_dirs = extra_dirs(spec.agent_mcp.as_ref());
    let model = result.get("model").and_then(Value::as_str);
    let mut live = CodexLive::new(
        client,
        thread_id.to_string(),
        &spec.cwd,
        extra_dirs,
        model.map(str::to_string),
        str_at(&result, "/reasoningEffort").map(str::to_string),
    );
    if spec.resume.is_some() {
        let items = history::read(&mut live.client, thread, &spec.cwd).await?;
        live.queue.push_back(SessionEvent::History { items });
    }
    let list = call(&mut live.client, "model/list", json!({})).await.ok();
    live.model_efforts = model_efforts(list.as_ref());
    live.shown_efforts = live.efforts_of(model);
    if !live.shown_efforts.is_empty() {
        let default = live.default_effort(live.model.as_ref());
        live.shown_effort = live.effort.clone().or(default);
    }
    live.queue.push_back(SessionEvent::Ready {
        agent_session_id: live.thread_id.clone(),
        models: models(list.as_ref(), model),
        model: model.map(str::to_string),
        modes: modes(),
        mode: Some(AUTO_MODE.to_string()),
        efforts: live.shown_efforts.clone(),
        effort: live.shown_effort.clone(),
    });
    Ok(Box::new(live))
}

#[async_trait::async_trait]
impl LiveSession for CodexLive {
    fn agent_session_id(&self) -> &str {
        &self.thread_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            let _ = self.flush().await;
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
                    self.pending.clear();
                    self.outbox.clear();
                    self.interrupt_due = None;
                    self.unread.clear();
                    return Some(SessionEvent::Exited {
                        reason: info.reason(),
                    });
                }
            }
        }
    }

    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        let _ = self.flush().await;
        let (params, switches) = self.turn_params(prompt);
        let id = self.client.request("turn/start", params).await?;
        self.pending.insert(
            id,
            Waiting::TurnStart {
                switches,
                prompt_id: None,
            },
        );
        self.running = true;
        Ok(())
    }

    /// Codex takes no `turn/steer` before `turn/started` or while it compacts.
    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        // Once the exit is read stdin may still take a line.
        if self.exited {
            return Err(DriverError::Exited);
        }
        self.unread.push_back(Unread {
            prompt_id: prompt_id.to_string(),
            prompt: prompt.clone(),
            state: Handed::Kept,
        });
        self.send_kept();
        let sent = self.flush().await;
        if sent.is_err() {
            self.unread.retain(|m| m.prompt_id != prompt_id);
        }
        sent
    }

    /// Codex's compaction takes no instruction.
    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        match cmd {
            HubCommand::Compact { .. } => {
                let _ = self.flush().await;
                let params = json!({"threadId": self.thread_id});
                let id = self.client.request("thread/compact/start", params).await?;
                self.pending.insert(id, Waiting::Compact);
                self.running = true;
                self.compaction.sent = true;
            }
        }
        Ok(())
    }

    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        let is_child = self.tracker.agent_path(task_id).is_some()
            || self.tracker.child_turn(task_id).is_some();
        let is_command = self
            .background
            .iter()
            .any(|item| item.id == task_id && item.kind == BackgroundKind::Shell);
        let (reply, receiver) = tokio::sync::oneshot::channel();
        if is_child {
            let Some(turn) = self.tracker.child_turn(task_id) else {
                return Ok(done());
            };
            let items = self.tracker.mark_stopping(task_id, &turn);
            self.send_later(
                "turn/interrupt",
                json!({"threadId": task_id, "turnId": turn}),
                Waiting::Interrupt {
                    reply: Some(reply),
                    thread: task_id.to_string(),
                    items,
                },
            );
        } else if is_command {
            let thread = self
                .tracker
                .thread_of(task_id)
                .unwrap_or_else(|| self.thread_id.clone());
            self.stop_command(&thread, task_id, Some(reply));
        } else {
            return Err(DriverError::Rejected("no such background task".to_string()));
        }
        let _ = self.flush().await;
        Ok(receiver)
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        if !self.running {
            self.drop_unread();
            return Ok(done());
        }
        let (reply, receiver) = tokio::sync::oneshot::channel();
        if self.turn.is_some() {
            self.begin_interrupt(reply);
            let _ = self.flush().await;
        } else {
            answer_reply(self.interrupt_due.take(), Ok(()));
            self.interrupt_due = Some(reply);
        }
        Ok(receiver)
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        let at = self.asked_at(request_id)?;
        let asked = &self.requests[at];
        let result = requests::to_result(&asked.method, &asked.params, &answer);
        let label = answer_label(&asked.request, &answer);
        self.respond(at, result, label).await
    }

    async fn refuse(
        &mut self,
        request_id: &str,
        _words: &str,
        _from: WordsFrom,
    ) -> Result<(), DriverError> {
        let at = self.asked_at(request_id)?;
        let asked = &self.requests[at];
        let result = refusal(&asked.method, &asked.params)
            .unwrap_or_else(|| requests::unanswered(&asked.request.questions));
        self.respond(at, result, REPLIED.to_string()).await
    }

    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        self.next_model = Some(model.to_string());
        self.shown_model = Some(model.to_string());
        self.queue.push_back(SessionEvent::ModelChanged {
            model: model.to_string(),
        });
        self.fit_effort(self.shown_effort.clone());
        Ok(done())
    }

    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        if !self.shown_efforts.iter().any(|choice| choice.id == effort) {
            return Err(DriverError::Rejected("unknown effort".to_string()));
        }
        self.next_effort = Some(effort.to_string());
        self.next_is_default = false;
        self.shown_effort = Some(effort.to_string());
        self.queue.push_back(SessionEvent::EffortChanged {
            efforts: self.shown_efforts.clone(),
            effort: self.shown_effort.clone(),
        });
        Ok(done())
    }

    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        if mode_policies(mode, &self.extra_dirs).is_none() {
            return Err(DriverError::Rejected("unknown mode".to_string()));
        }
        self.next_mode = Some(mode.to_string());
        self.queue.push_back(SessionEvent::ModeChanged {
            mode: mode.to_string(),
        });
        Ok(done())
    }

    /// Codex takes `thread/name/set` during a turn too, without touching the turn.
    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        // Once the exit is read stdin may still take a line, and its answer would never come.
        if self.exited {
            return Err(DriverError::Exited);
        }
        let _ = self.flush().await;
        let params = json!({"threadId": self.thread_id, "name": title});
        let id = self.client.request("thread/name/set", params).await?;
        let (reply, receiver) = tokio::sync::oneshot::channel();
        self.pending.insert(id, Waiting::Rename { reply });
        Ok(Some(receiver))
    }

    /// Codex ends at the end of its stdin.
    async fn close(&mut self) {
        self.client.process().close_stdin();
    }

    fn kill(&mut self) {
        self.client.kill();
    }
}
