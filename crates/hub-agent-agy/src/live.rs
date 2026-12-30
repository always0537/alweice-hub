use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hub_agent_base::adapters::jsonrpc::{
    METHOD_NOT_FOUND, MessageOrExit, RpcClient, RpcError, RpcMessage,
};
use hub_agent_base::agent_mcp::SERVER_NAME;
use hub_agent_base::session::{
    AgentMcpSpec, Answer, Choice, DriverError, ExistingSession, HubCommand, ListReply, LiveSession,
    OptionRole, Prompt, REPLIED, Reply, Request, RequestKind, RequestOption, RequestOutcome,
    SessionEvent, StartSpec, Trigger, TurnEnd, WordsFrom, command, title_as_written,
    valid_session_id,
};
use hub_agent_base::{AgentEnv, AgentKind};
use serde_json::{Value, json};

use super::Agy;
use super::background::OpenCalls;
use super::plugins::switched_folders;
use super::reading::{Reading, ends_step};
use super::sessions::{
    Replay, Updates, check_initialized, entries_of, in_folder, initialize_params, spawn_acp,
    text_of,
};

#[cfg(test)]
mod tests;

/// agy sends no sign when it starts a reply by itself between turns.
pub(super) struct AgyLive {
    client: RpcClient,
    session_id: String,
    cwd: PathBuf,
    home: PathBuf,
    queue: VecDeque<SessionEvent>,
    outbox: VecDeque<Value>,
    updates: Updates,
    running: bool,
    /// agy answers a prompt with `end_turn` as soon as it gets the next, while its work goes on:
    /// only the response to the last one sent ends the turn.
    unanswered: Vec<Sent>,
    compacting: bool,
    stopping: bool,
    waiting: VecDeque<Added>,
    reading: Reading,
    /// agy reads these with the next prompt that starts a turn; a `/compact` does not count.
    deferred: Vec<String>,
    starting: Option<Starting>,
    open: OpenCalls,
    reply_pending: bool,
    requests: Vec<Asked>,
    asked: u64,
    pending: HashMap<u64, (ReplySender, Switch)>,
    listings: HashMap<u64, ListSender>,
    has_models: bool,
    model_option: Option<String>,
    model: Option<String>,
    effort: Effort,
    mode: Option<String>,
    title: Option<String>,
    exited: bool,
}

struct Added {
    prompt_id: String,
    prompt: Prompt,
}

struct Sent {
    id: u64,
    prompt_id: Option<String>,
}

struct Starting {
    /// agy repeats it as a `user_message_chunk` when it reads it, after those of the deferred
    /// ones (it leaves some out).
    text: String,
    prompt_id: Option<String>,
}

type ReplySender = tokio::sync::oneshot::Sender<Result<(), DriverError>>;

type ListSender = tokio::sync::oneshot::Sender<Result<Vec<ExistingSession>, DriverError>>;

enum Switch {
    Mode(String),
    Model(String),
    Option {
        category: &'static str,
        value: String,
    },
}

const MODEL: &str = "model";
const EFFORT: &str = "thought_level";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Effort {
    option: Option<String>,
    choices: Vec<Choice>,
    current: Option<String>,
}

impl Effort {
    fn of(result: &Value) -> Effort {
        let Some(option) = config_option(result, EFFORT) else {
            return Effort::default();
        };
        let (choices, current) = choices_of(option, "options", "value", "currentValue");
        Effort {
            option: str_of(option, "id"),
            choices,
            current,
        }
    }
}

fn config_option<'a>(result: &'a Value, category: &str) -> Option<&'a Value> {
    result
        .get("configOptions")?
        .as_array()?
        .iter()
        .find(|option| option["category"] == category)
}

fn str_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

struct Asked {
    request_id: String,
    /// A number or a string, sent back as it is.
    rpc_id: Value,
    options: Vec<RequestOption>,
    reject: Option<String>,
}

fn permission_outcome(outcome: Value) -> Value {
    json!({"outcome": outcome})
}

fn turn_end(result: Result<Value, RpcError>) -> TurnEnd {
    match result {
        Err(e) => TurnEnd::Error { message: e.message },
        Ok(result) => match result.get("stopReason").and_then(Value::as_str) {
            Some("end_turn") => TurnEnd::Done,
            Some("cancelled") => TurnEnd::Interrupted,
            Some(reason) => TurnEnd::Error {
                message: format!("stopped: {reason}"),
            },
            None => TurnEnd::Error {
                message: "session/prompt response has no stopReason".to_string(),
            },
        },
    }
}

fn blocks_of(prompt: &Prompt) -> Vec<Value> {
    let mut blocks: Vec<Value> = prompt
        .pictures
        .iter()
        .map(|picture| {
            json!({
                "type": "image",
                "data": &*picture.base64,
                "mimeType": picture.media_type,
            })
        })
        .collect();
    if blocks.is_empty() || !prompt.text.is_empty() {
        blocks.push(json!({"type": "text", "text": prompt.text}));
    }
    blocks
}

struct Lists {
    models: Vec<Choice>,
    model: Option<String>,
    modes: Vec<Choice>,
    mode: Option<String>,
}

fn choices_of(
    object: &Value,
    list: &str,
    id_key: &str,
    current: &str,
) -> (Vec<Choice>, Option<String>) {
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
    (choices, str_of(object, current))
}

impl Lists {
    /// agy 1.5.27's `models` has one entry for each model with each effort, so the models come
    /// from the `configOptions` when there.
    fn of(result: &Value) -> Lists {
        let (models, model) = match config_option(result, MODEL) {
            Some(option) => choices_of(option, "options", "value", "currentValue"),
            None => choices_of(
                &result["models"],
                "availableModels",
                "modelId",
                "currentModelId",
            ),
        };
        let (modes, mode) = choices_of(&result["modes"], "availableModes", "id", "currentModeId");
        Lists {
            models,
            model,
            modes,
            mode,
        }
    }
}

impl AgyLive {
    fn new(client: RpcClient, cwd: &Path, home: &Path) -> AgyLive {
        AgyLive {
            client,
            session_id: String::new(),
            cwd: cwd.to_path_buf(),
            home: home.to_path_buf(),
            queue: VecDeque::new(),
            outbox: VecDeque::new(),
            updates: Updates::new(cwd),
            running: false,
            unanswered: Vec::new(),
            compacting: false,
            stopping: false,
            waiting: VecDeque::new(),
            reading: Reading::default(),
            deferred: Vec::new(),
            starting: None,
            open: OpenCalls::default(),
            reply_pending: false,
            requests: Vec::new(),
            asked: 0,
            pending: HashMap::new(),
            listings: HashMap::new(),
            has_models: false,
            model_option: None,
            model: None,
            effort: Effort::default(),
            mode: None,
            title: None,
            exited: false,
        }
    }

    async fn flush(&mut self) {
        while let Some(line) = self.outbox.pop_front() {
            if self.client.process().send_line(&line).await.is_err() {
                self.outbox.clear();
                return;
            }
        }
    }

    /// agy waits for good when a request is left unanswered.
    fn refuse(&mut self, id: Value) {
        self.outbox.push_back(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": METHOD_NOT_FOUND, "message": "Method not found"},
        }));
    }

    /// Not `RpcClient::call`: its `next_message` does not see the process end while something it
    /// started holds stdout.
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        on_update: &mut (dyn FnMut(&Value) + Send),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        let id = self.client.request(method, params).await.ok();
        loop {
            self.flush().await;
            match self.client.next_message_or_exit().await {
                MessageOrExit::Exited(info) => {
                    return Err(DriverError::Spawn(
                        info.reason().unwrap_or_else(|| "exit code 0".to_string()),
                    ));
                }
                MessageOrExit::Message(RpcMessage::Response { id: got, result })
                    if Some(got) == id =>
                {
                    return Ok(result);
                }
                MessageOrExit::Message(RpcMessage::Response { .. }) => {}
                MessageOrExit::Message(RpcMessage::Request { id, .. }) => self.refuse(id),
                MessageOrExit::Message(RpcMessage::Notification { method, params }) => {
                    if method == "session/update" {
                        on_update(&params);
                    }
                }
            }
        }
    }

    async fn send_prompt(
        &mut self,
        prompt: &Prompt,
        prompt_id: Option<String>,
    ) -> Result<(), DriverError> {
        let params = json!({"sessionId": self.session_id, "prompt": blocks_of(prompt)});
        let id = self.client.next_id();
        self.unanswered.push(Sent { id, prompt_id });
        let sent = self.client.request("session/prompt", params).await;
        if sent.is_err() {
            self.unanswered.retain(|sent| sent.id != id);
        }
        sent.map(|_| ())
    }

    async fn start_turn(
        &mut self,
        prompt: &Prompt,
        prompt_id: Option<String>,
        compact: bool,
    ) -> Result<(), DriverError> {
        self.unanswered.clear();
        self.running = true;
        self.compacting = compact;
        if !compact && !self.deferred.is_empty() {
            self.starting = Some(Starting {
                text: prompt.text.clone(),
                prompt_id: prompt_id.clone(),
            });
        }
        self.reply_pending = false;
        self.updates.end_message();
        let sent = self.send_prompt(prompt, prompt_id).await;
        if sent.is_err() {
            self.running = false;
            self.compacting = false;
            self.starting = None;
        }
        sent
    }

    /// agy reads prompts sent close together out of order unless each waits for the response to
    /// the one before the last.
    fn takes_prompt(&self) -> bool {
        !self.compacting && !self.stopping && self.unanswered.len() < 2
    }

    async fn send_added(&mut self, added: &Added) -> Result<(), DriverError> {
        let id = &added.prompt_id;
        if self.running {
            self.reading.sent(id);
            let sent = self.send_prompt(&added.prompt, Some(id.clone())).await;
            if sent.is_err() {
                self.reading.remove(id);
            }
            return sent;
        }
        let before = self.queue.len();
        self.queue.push_back(SessionEvent::TurnStarted {});
        let mut to_come = None;
        if self.deferred.is_empty() {
            self.read(vec![id.clone()], false);
        } else {
            to_come = Some(id.clone());
        }
        let sent = self.start_turn(&added.prompt, to_come, false).await;
        if sent.is_err() {
            self.queue.truncate(before);
        }
        sent
    }

    async fn send_waiting(&mut self) {
        while self.takes_prompt()
            && let Some(added) = self.waiting.pop_front()
        {
            if self.send_added(&added).await.is_err() {
                self.waiting.push_front(added);
                return;
            }
        }
    }

    fn prompt_answered(&mut self, sent: Sent, last: bool, result: Result<Value, RpcError>) {
        if let Err(e) = &result
            && let Some(id) = sent.prompt_id
            && (self.reading.remove(&id) || self.forget_start(&id))
        {
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: id,
                reason: Some(e.message.clone()),
            });
            if !self.unanswered.is_empty() || (!self.waiting.is_empty() && !self.stopping) {
                return;
            }
        }
        if last {
            self.end_turn(turn_end(result));
        }
    }

    fn end_turn(&mut self, end: TurnEnd) {
        self.running = false;
        self.stopping = false;
        self.unanswered.clear();
        let compacted = std::mem::take(&mut self.compacting);
        if compacted {
            // agy tells nothing of the compaction itself: it went well when its turn did.
            self.queue.push_back(SessionEvent::CompactEnded {
                ok: end == TurnEnd::Done,
            });
        }
        if end == TurnEnd::Done {
            self.read_deferred();
            let unread = self.reading.end_turn();
            self.read(unread, true);
        } else {
            self.defer_unread();
        }
        let go_on = match end {
            TurnEnd::Done => true,
            TurnEnd::Interrupted => !compacted,
            TurnEnd::Error { .. } => false,
        };
        if !go_on {
            self.drop_waiting();
        }
        self.queue.push_back(SessionEvent::TurnEnded(end));
    }

    fn read(&mut self, ids: Vec<String>, mid_turn: bool) {
        self.queue
            .extend(ids.into_iter().map(|prompt_id| SessionEvent::PromptTaken {
                prompt_id,
                mid_turn,
            }));
    }

    fn read_deferred(&mut self) {
        if let Some(starting) = self.starting.take() {
            let mut ids = std::mem::take(&mut self.deferred);
            ids.extend(starting.prompt_id);
            self.read(ids, false);
        }
    }

    fn forget_start(&mut self, prompt_id: &str) -> bool {
        self.starting.as_mut().is_some_and(|starting| {
            starting
                .prompt_id
                .take_if(|id| id.as_str() == prompt_id)
                .is_some()
        })
    }

    fn defer_unread(&mut self) {
        let start = self.starting.take().and_then(|starting| starting.prompt_id);
        for prompt_id in start.into_iter().chain(self.reading.end_turn()) {
            self.deferred.push(prompt_id.clone());
            self.queue
                .push_back(SessionEvent::PromptDeferred { prompt_id });
        }
    }

    fn drop_waiting(&mut self) {
        let dropped = self
            .waiting
            .drain(..)
            .map(|added| SessionEvent::PromptDropped {
                prompt_id: added.prompt_id,
                reason: None,
            });
        self.queue.extend(dropped);
    }

    fn take(&mut self, message: RpcMessage) {
        match message {
            RpcMessage::Response { id, result } => {
                if let Some(at) = self.unanswered.iter().position(|sent| sent.id == id) {
                    let sent = self.unanswered.remove(at);
                    self.prompt_answered(sent, at == self.unanswered.len(), result);
                } else if let Some((reply, switch)) = self.pending.remove(&id) {
                    self.switched(reply, switch, result);
                } else if let Some(reply) = self.listings.remove(&id) {
                    let listed = result
                        .map_err(|e| DriverError::Protocol(e.message))
                        .and_then(entries_of)
                        .map(|entries| in_folder(&entries, &self.cwd, &self.home));
                    let _ = reply.send(listed);
                }
            }
            RpcMessage::Request { id, method, params } => {
                if method == "session/request_permission" {
                    self.ask(id, &params);
                } else {
                    self.refuse(id);
                }
            }
            RpcMessage::Notification { method, params } => {
                if method == "session/update"
                    && params.get("sessionId").and_then(Value::as_str)
                        == Some(self.session_id.as_str())
                    && let Some(update) = params.get("update")
                {
                    self.take_update(update);
                }
            }
        }
    }

    fn asked_at(&self, request_id: &str) -> Result<usize, DriverError> {
        self.requests
            .iter()
            .position(|asked| asked.request_id == request_id)
            .ok_or_else(|| DriverError::Protocol(format!("no pending request {request_id}")))
    }

    async fn respond(
        &mut self,
        at: usize,
        outcome: Value,
        label: String,
    ) -> Result<(), DriverError> {
        let rpc_id = self.requests[at].rpc_id.clone();
        self.flush().await;
        self.client
            .respond(&rpc_id, permission_outcome(outcome))
            .await?;
        let asked = self.requests.remove(at);
        self.queue.push_back(SessionEvent::RequestClosed {
            request_id: asked.request_id,
            outcome: RequestOutcome::Answered,
            label: Some(label),
            by: None,
        });
        Ok(())
    }

    fn ask(&mut self, rpc_id: Value, params: &Value) {
        let title = params
            .get("toolCall")
            .and_then(|call| call.get("title"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let options: Vec<RequestOption> = params
            .get("options")
            .and_then(Value::as_array)
            .map(|options| {
                options
                    .iter()
                    .filter_map(|option| {
                        let id = option.get("optionId")?.as_str()?;
                        let label = option.get("name").and_then(Value::as_str).unwrap_or(id);
                        let role = match option.get("kind").and_then(Value::as_str) {
                            Some("allow_once") => Some(OptionRole::Once),
                            Some("allow_always") => Some(OptionRole::Always),
                            _ => None,
                        };
                        Some(RequestOption {
                            id: id.to_string(),
                            label: label.to_string(),
                            role,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let of_kind = |kind: &str| {
            let offered = params.get("options")?.as_array()?;
            let option = offered.iter().find(|o| o["kind"] == kind)?;
            option.get("optionId")?.as_str().map(str::to_string)
        };
        let reject = of_kind("reject_once").or_else(|| of_kind("reject_always"));
        self.asked += 1;
        let request_id = format!("q{}", self.asked);
        self.requests.push(Asked {
            request_id: request_id.clone(),
            rpc_id,
            options: options.clone(),
            reject,
        });
        self.queue.push_back(SessionEvent::Request(Request {
            request_id,
            kind: RequestKind::Permission,
            title: title.to_string(),
            body: None,
            options,
            questions: Vec::new(),
        }));
    }

    fn take_update(&mut self, update: &Value) {
        let field = |key: &str| update.get(key).and_then(Value::as_str);
        if let Some(starting) = &self.starting {
            let read = match field("sessionUpdate") {
                Some("user_message_chunk") => text_of(update) == Some(starting.text.as_str()),
                Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call") => true,
                Some("usage_update") => ends_step(update),
                _ => false,
            };
            if read {
                self.read_deferred();
            }
        }
        let read = self.reading.take(update);
        self.read(read, true);
        match field("sessionUpdate") {
            // agy can switch modes by itself.
            Some("current_mode_update") => {
                if let Some(mode) = field("currentModeId")
                    && self.mode.as_deref() != Some(mode)
                {
                    self.mode = Some(mode.to_string());
                    self.queue.push_back(SessionEvent::ModeChanged {
                        mode: mode.to_string(),
                    });
                }
            }
            // `config_option_update` is left out on purpose: agy sends it late and out of order
            // (measured), so an older value would replace the one just picked.
            Some("session_info_update") => {
                if let Some(title) = field("title").map(title_as_written)
                    && !title.is_empty()
                    && self.title.as_ref() != Some(&title)
                {
                    self.title = Some(title.clone());
                    // agy cannot tell whether the user or agy gave the name.
                    self.queue.push_back(SessionEvent::Title {
                        title,
                        by_user: false,
                    });
                }
            }
            _ => {}
        }
        let events = self.updates.events(update);
        self.queue.extend(events);
        self.open.take(update, now_ms());
        if let Some(items) = self.open.changed() {
            self.queue.push_back(SessionEvent::Background { items });
        }
        match field("sessionUpdate") {
            Some("agent_message_chunk")
                if !self.running && text_of(update).is_some_and(|t| !t.is_empty()) =>
            {
                self.reply_pending = true;
            }
            Some("usage_update") if self.reply_pending => {
                self.reply_pending = false;
                self.queue.push_back(SessionEvent::ReplyArrived {});
            }
            _ => {}
        }
    }

    fn switched(&mut self, reply: ReplySender, switch: Switch, result: Result<Value, RpcError>) {
        match result {
            Err(e) => {
                let _ = reply.send(Err(DriverError::Rejected(e.message)));
            }
            Ok(result) => {
                let event = match switch {
                    Switch::Mode(mode) => {
                        self.mode = Some(mode.clone());
                        SessionEvent::ModeChanged { mode }
                    }
                    Switch::Model(model) => SessionEvent::ModelChanged { model },
                    Switch::Option { category, value } => {
                        self.take_options(&result);
                        let current = config_option(&result, category)
                            .and_then(|option| str_of(option, "currentValue"));
                        let taken = if current.as_ref() == Some(&value) {
                            Ok(())
                        } else {
                            Err(DriverError::Rejected(format!(
                                "{} didn't switch to {value}",
                                Agy.kind_name()
                            )))
                        };
                        let _ = reply.send(taken);
                        return;
                    }
                };
                let _ = reply.send(Ok(()));
                self.queue.push_back(event);
            }
        }
    }

    /// agy picks another effort by itself when the new model does not have the one in use.
    fn take_options(&mut self, result: &Value) {
        let Some(option) = config_option(result, MODEL) else {
            return;
        };
        let model = str_of(option, "currentValue");
        if model != self.model {
            self.model = model.clone();
            if let Some(model) = model {
                self.queue.push_back(SessionEvent::ModelChanged { model });
            }
        }
        let effort = Effort::of(result);
        if effort != self.effort {
            self.effort = effort.clone();
            self.queue.push_back(SessionEvent::EffortChanged {
                efforts: effort.choices,
                effort: effort.current,
            });
        }
    }

    async fn send_option(
        &mut self,
        id: &str,
        category: &'static str,
        value: &str,
    ) -> Result<Reply, DriverError> {
        let params = json!({"sessionId": self.session_id, "configId": id, "value": value});
        let switch = Switch::Option {
            category,
            value: value.to_string(),
        };
        self.send_switch("session/set_config_option", params, switch)
            .await
    }

    async fn send_switch(
        &mut self,
        method: &str,
        params: Value,
        switch: Switch,
    ) -> Result<Reply, DriverError> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let id = self.client.request(method, params).await?;
        self.pending.insert(id, (reply, switch));
        Ok(receiver)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

const AUTO_MODE: &str = "auto";

pub(super) async fn start(
    env: &AgentEnv,
    spec: StartSpec,
) -> Result<Box<dyn LiveSession>, DriverError> {
    if let Some(id) = &spec.resume
        && !valid_session_id(id)
    {
        return Err(DriverError::HistoryMissing);
    }
    let mut live = AgyLive::new(
        spawn_acp(env, &spec.cwd, &spec.variables)?,
        &spec.cwd,
        &env.home,
    );
    let result = live
        .call("initialize", initialize_params(), &mut |_| {})
        .await?
        .map_err(|e| DriverError::Protocol(e.message))?;
    check_initialized(&result)?;
    let caps = McpCapabilities::of(&result);
    let folders = match spec.plugins {
        None => Vec::new(),
        Some(plugins) => {
            let home = env.home.clone();
            tokio::task::spawn_blocking(move || switched_folders(&home, &plugins, caps.dirs))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
                .map_err(DriverError::Plugins)?
        }
    };
    let mount = Mount::of(spec.agent_mcp.as_ref(), caps);
    let (session_id, result) = match spec.resume {
        None => new_session(&mut live, &spec.cwd, mount.as_ref(), &folders).await?,
        Some(id) => {
            let (result, items) =
                load_session(&mut live, &id, &spec.cwd, mount.as_ref(), &folders).await?;
            live.queue.push_back(SessionEvent::History { items });
            (id, result)
        }
    };
    let mut lists = Lists::of(&result);
    live.session_id = session_id.clone();
    live.has_models = !lists.models.is_empty();
    live.model_option = config_option(&result, MODEL).and_then(|option| str_of(option, "id"));
    live.model = lists.model.clone();
    live.effort = Effort::of(&result);
    // An agy version without auto mode refuses it and keeps its own.
    if lists.mode.as_deref() != Some(AUTO_MODE) && lists.modes.iter().any(|m| m.id == AUTO_MODE) {
        let params = json!({"sessionId": session_id, "modeId": AUTO_MODE});
        if let Ok(Ok(_)) = live.call("session/set_mode", params, &mut |_| {}).await {
            lists.mode = Some(AUTO_MODE.to_string());
        }
    }
    live.mode = lists.mode.clone();
    live.queue.push_back(SessionEvent::Ready {
        agent_session_id: session_id,
        models: lists.models,
        model: lists.model,
        modes: lists.modes,
        mode: lists.mode,
        efforts: live.effort.choices.clone(),
        effort: live.effort.current.clone(),
    });
    Ok(Box::new(live))
}

/// agy 1.5.27 also sends snake_case copies of these camelCase keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct McpCapabilities {
    http: bool,
    dirs: bool,
    guide: bool,
}

impl McpCapabilities {
    fn of(initialize: &Value) -> McpCapabilities {
        let caps = &initialize["agentCapabilities"];
        McpCapabilities {
            http: caps["mcpCapabilities"]["http"] == Value::Bool(true),
            dirs: caps["sessionCapabilities"]
                .as_object()
                .is_some_and(|session| session.contains_key("additionalDirectories")),
            guide: caps["_meta"]["antigravity"]["systemPrompt"]["append"] == Value::Bool(true),
        }
    }
}

/// Not `agy acp --add-dir`: a version that does not know the flag would not start at all.
/// `session/load` sends no guide: agy keeps it with the session.
struct Mount<'a> {
    mcp: &'a AgentMcpSpec,
    caps: McpCapabilities,
}

impl<'a> Mount<'a> {
    fn of(mcp: Option<&'a AgentMcpSpec>, caps: McpCapabilities) -> Option<Mount<'a>> {
        mcp.filter(|_| caps.http).map(|mcp| Mount { mcp, caps })
    }

    fn add_to(&self, params: &mut Value, guide: bool) {
        params["mcpServers"] = json!([{
            "type": "http",
            "name": SERVER_NAME,
            "url": self.mcp.mcp_url,
            "headers": [{"name": "Authorization", "value": format!("Bearer {}", self.mcp.key)}],
        }]);
        if self.caps.dirs {
            let dirs: Vec<String> = self
                .mcp
                .extra_dirs
                .iter()
                .map(|dir| dir.to_string_lossy().into_owned())
                .collect();
            params["additionalDirectories"] = json!(dirs);
        }
        if guide && self.caps.guide {
            params["_meta"] =
                json!({"antigravity": {"systemPrompt": {"append": self.mcp.guide_text}}});
        }
    }
}

fn add_folders(params: &mut Value, folders: &[PathBuf]) {
    if folders.is_empty() {
        return;
    }
    let folders = folders.iter().map(|dir| json!(dir.to_string_lossy()));
    match params["additionalDirectories"].as_array_mut() {
        Some(all) => all.extend(folders),
        None => params["additionalDirectories"] = folders.collect(),
    }
}

async fn new_session(
    live: &mut AgyLive,
    cwd: &Path,
    mount: Option<&Mount<'_>>,
    folders: &[PathBuf],
) -> Result<(String, Value), DriverError> {
    let mut params = json!({"cwd": cwd.to_string_lossy(), "mcpServers": []});
    if let Some(mount) = mount {
        mount.add_to(&mut params, true);
    }
    add_folders(&mut params, folders);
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

async fn load_session(
    live: &mut AgyLive,
    id: &str,
    cwd: &Path,
    mount: Option<&Mount<'_>>,
    folders: &[PathBuf],
) -> Result<(Value, Vec<hub_agent_base::session::Item>), DriverError> {
    let mut replay = Replay::new(cwd);
    let mut params = json!({"sessionId": id, "cwd": cwd.to_string_lossy(), "mcpServers": []});
    if let Some(mount) = mount {
        mount.add_to(&mut params, false);
    }
    add_folders(&mut params, folders);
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
    let (items, mut updates) = replay.into_parts();
    updates.go_live();
    live.updates = updates;
    Ok((result, items))
}

#[async_trait::async_trait]
impl LiveSession for AgyLive {
    fn agent_session_id(&self) -> &str {
        &self.session_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            self.flush().await;
            self.send_waiting().await;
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
                    self.defer_unread();
                    self.drop_waiting();
                    self.pending.clear();
                    self.listings.clear();
                    self.running = false;
                    self.compacting = false;
                    self.stopping = false;
                    self.unanswered.clear();
                    self.queue.push_back(SessionEvent::Exited {
                        reason: info.reason(),
                    });
                }
            }
        }
    }

    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        self.start_turn(prompt, None, false).await?;
        self.queue.push_back(SessionEvent::TurnStarted {});
        Ok(())
    }

    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        let added = Added {
            prompt_id: prompt_id.to_string(),
            prompt: prompt.clone(),
        };
        if self.waiting.is_empty() && self.takes_prompt() {
            return self.send_added(&added).await;
        }
        self.waiting.push_back(added);
        Ok(())
    }

    /// agy runs `/compact` itself when it comes as a prompt, and sends no sign of a compaction
    /// starting or ending.
    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        match cmd {
            HubCommand::Compact { .. } => {
                let command = Prompt::from(command::text_of(cmd).as_str());
                self.start_turn(&command, None, true).await?;
                self.queue.push_back(SessionEvent::TurnStarted {});
                self.queue.push_back(SessionEvent::CompactStarted {
                    trigger: Trigger::Manual,
                });
            }
        }
        Ok(())
    }

    /// ACP wants each waiting permission request answered `cancelled` before `session/cancel`,
    /// which has no response: agy ends the turn with `stopReason: cancelled`.
    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        self.flush().await;
        while let Some(asked) = self.requests.first() {
            let outcome = permission_outcome(json!({"outcome": "cancelled"}));
            self.client.respond(&asked.rpc_id, outcome).await?;
            let asked = self.requests.remove(0);
            self.queue.push_back(SessionEvent::RequestClosed {
                request_id: asked.request_id,
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            });
        }
        let params = json!({"sessionId": self.session_id});
        self.client.notify("session/cancel", params).await?;
        self.stopping = self.running;
        self.drop_waiting();
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let _ = reply.send(Ok(()));
        Ok(receiver)
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        let at = self.asked_at(request_id)?;
        let Answer::Option { option_id } = answer else {
            return Err(DriverError::Protocol(
                "agy requests take one option".to_string(),
            ));
        };
        let asked = &self.requests[at];
        let Some(option) = asked.options.iter().find(|o| o.id == option_id) else {
            return Err(DriverError::Protocol(format!(
                "request {request_id} has no option {option_id}"
            )));
        };
        let label = option.label.clone();
        let outcome = json!({"outcome": "selected", "optionId": option_id});
        self.respond(at, outcome, label).await
    }

    async fn refuse(
        &mut self,
        request_id: &str,
        _words: &str,
        _from: WordsFrom,
    ) -> Result<(), DriverError> {
        let at = self.asked_at(request_id)?;
        let outcome = match &self.requests[at].reject {
            Some(id) => json!({"outcome": "selected", "optionId": id}),
            None => json!({"outcome": "cancelled"}),
        };
        self.respond(at, outcome, REPLIED.to_string()).await
    }

    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        if !self.has_models {
            return Err(DriverError::Rejected(format!(
                "{} doesn't support switching models",
                Agy.kind_name()
            )));
        }
        if let Some(id) = self.model_option.clone() {
            return self.send_option(&id, MODEL, model).await;
        }
        let params = json!({"sessionId": self.session_id, "modelId": model});
        self.send_switch(
            "session/set_model",
            params,
            Switch::Model(model.to_string()),
        )
        .await
    }

    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let params = json!({"sessionId": self.session_id, "modeId": mode});
        self.send_switch("session/set_mode", params, Switch::Mode(mode.to_string()))
            .await
    }

    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let Some(id) = self.effort.option.clone() else {
            return Err(DriverError::Rejected(
                "this model has no effort to switch".to_string(),
            ));
        };
        self.send_option(&id, EFFORT, effort).await
    }

    async fn list_existing(&mut self) -> Result<Option<ListReply>, DriverError> {
        let params = json!({"cwd": self.cwd.to_string_lossy()});
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let id = self.client.request("session/list", params).await?;
        self.listings.insert(id, reply);
        Ok(Some(receiver))
    }

    async fn close(&mut self) {
        let params = json!({"sessionId": self.session_id});
        let _ = self.client.request("session/close", params).await;
        self.client.process().close_stdin();
    }

    fn kill(&mut self) {
        self.client.kill();
    }
}
