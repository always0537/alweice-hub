//! A live agy session: one `agy acp` running in the working folder, talked with over ACP
//! (ADR-04-2, ADR-04-4). `session/new` or `session/load` starts it; `session/prompt`,
//! `session/request_permission`, `session/cancel`, `session/set_mode`,
//! `session/set_config_option` (`session/set_model` for an agy without config options),
//! `session/list` and `session/close` drive it.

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
    SessionEvent, StartSpec, Trigger, TurnEnd, command, title_as_written, valid_session_id,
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

/// A running `agy acp` with one session. See the module documentation.
/// A reply agy sends by itself between turns is told with `ReplyArrived`, not as a turn: agy
/// sends no sign when it starts one.
pub(super) struct AgyLive {
    client: RpcClient,
    session_id: String,
    cwd: PathBuf,
    /// The home folder, which comparing folders needs.
    home: PathBuf,
    /// Events read but not handed out yet.
    queue: VecDeque<SessionEvent>,
    /// Lines to write on stdin before reading on (answers to agy's requests). Kept here so a
    /// `next_event` cancelled part way still writes them.
    outbox: VecDeque<Value>,
    /// The mapping of updates to events, carried on from the replay when resumed.
    updates: Updates,
    /// A turn runs.
    running: bool,
    /// The turn's `session/prompt`s whose response has not come yet, oldest first. agy answers
    /// one with `end_turn` as soon as it gets the next, while its work goes on, so only the
    /// response to the last one sent ends the turn.
    unanswered: Vec<Sent>,
    /// The turn is a `/compact` the Hub ran (`run_command`): its response also ends the
    /// compaction.
    compacting: bool,
    /// `session/cancel` was sent and the turn's last response has not come yet.
    stopping: bool,
    /// Prompts of `add_prompt` not written to agy yet, in order.
    waiting: VecDeque<Added>,
    /// The prompts written to agy while the turn runs that it has not read yet, as far as can
    /// be told from its output. Fed only after the replay of a `session/load`.
    reading: Reading,
    /// The prompts handed out as `PromptDeferred`: agy keeps them and reads them with the next
    /// prompt that starts a turn, in order. A `/compact` does not make it read them.
    deferred: Vec<String>,
    /// The turn's first prompt, until there is a sign that agy has read it, and so `deferred`.
    /// Only while there are any.
    starting: Option<Starting>,
    /// The tool calls still open that are background work, and the list last handed out
    /// (DESIGN-19 D13, D14). Fed only after the replay of a `session/load`.
    open: OpenCalls,
    /// agy sent reply text by itself while no turn ran, and the `usage_update` that ends such a
    /// reply has not come yet (DESIGN-19 D15). agy sends no sign when it starts one.
    reply_pending: bool,
    /// agy's `session/request_permission` requests waiting for an answer, oldest first.
    requests: Vec<Asked>,
    /// How many requests have been handed out (`q1`, `q2`, ...).
    asked: u64,
    /// The Hub's `session/set_mode`, `session/set_config_option` and `session/set_model` waiting
    /// for agy's answer, by JSON-RPC id.
    pending: HashMap<u64, (ReplySender, Switch)>,
    /// The Hub's `session/list` waiting for agy's answer, by JSON-RPC id.
    listings: HashMap<u64, ListSender>,
    /// Whether `session/new` or `session/load` listed models to switch to.
    has_models: bool,
    /// The id of the config option that is the model; `None` for an agy without config options.
    model_option: Option<String>,
    /// The model in use, as last known.
    model: Option<String>,
    /// The efforts of the model in use.
    effort: Effort,
    /// The mode in use, as last known.
    mode: Option<String>,
    /// The last title handed out.
    title: Option<String>,
    /// `Exited` has been handed out.
    exited: bool,
}

/// A prompt given with `add_prompt`.
struct Added {
    prompt_id: String,
    prompt: Prompt,
}

/// A `session/prompt` written to agy.
struct Sent {
    /// Its JSON-RPC id.
    id: u64,
    /// The Hub's id of the prompt when it came through `add_prompt` and is not yet told as read
    /// when written.
    prompt_id: Option<String>,
}

/// See `AgyLive::starting`.
struct Starting {
    /// agy repeats it as a `user_message_chunk` when it reads it, after those of the deferred
    /// ones (it leaves some out).
    text: String,
    /// The Hub's id of it when it came through `add_prompt`.
    prompt_id: Option<String>,
}

/// What a [`Reply`] is answered through.
type ReplySender = tokio::sync::oneshot::Sender<Result<(), DriverError>>;

type ListSender = tokio::sync::oneshot::Sender<Result<Vec<ExistingSession>, DriverError>>;

/// A switch the Hub asked for.
enum Switch {
    Mode(String),
    /// With `session/set_model`.
    Model(String),
    /// With `session/set_config_option`, of the option of this category.
    Option {
        category: &'static str,
        value: String,
    },
}

/// The categories of the config options that are the model and the effort.
const MODEL: &str = "model";
const EFFORT: &str = "thought_level";

/// The effort option of the model in use; empty for a model without one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Effort {
    /// Its id.
    option: Option<String>,
    choices: Vec<Choice>,
    current: Option<String>,
}

impl Effort {
    /// From a result with `configOptions`.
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

/// The entry of a result's `configOptions` with this `category`.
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

/// A permission request of agy's waiting for an answer.
struct Asked {
    /// The Hub's id for it, `q<n>`.
    request_id: String,
    /// agy's JSON-RPC id for it, a number or a string, sent back as it is.
    rpc_id: Value,
    /// Its options, as handed out.
    options: Vec<RequestOption>,
    /// The option that only rejects, by its `kind`: `reject_once`, else `reject_always`.
    reject: Option<String>,
}

/// The JSON-RPC result that answers a permission request with `outcome`.
fn permission_outcome(outcome: Value) -> Value {
    json!({"outcome": outcome})
}

/// How a turn ended, from the response to `session/prompt` (DESIGN-05 I6, K118; DESIGN-04
/// K19): `end_turn` is done, `cancelled` interrupted, any other `stopReason` an error
/// `stopped: <stopReason>`, and a JSON-RPC error an error with its message.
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

/// The content blocks of a `session/prompt`: the pictures, then the text.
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

/// The `Ready` lists of a `session/new` or `session/load` result.
struct Lists {
    models: Vec<Choice>,
    model: Option<String>,
    modes: Vec<Choice>,
    mode: Option<String>,
}

/// What `object` offers: `object[list]`, each entry's `id_key` and `name` (the id when it has no
/// name), and `object[current]`.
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
    /// ACP's `modes: {currentModeId, availableModes: [{id, name}]}` and `models:
    /// {currentModelId, availableModels: [{modelId, name}]}`, as agy 1.5.27 gives them. The
    /// models come from the `configOptions` when there: `models` has one entry for each model
    /// with each effort.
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

    /// Writes what is waiting in the outbox. A line leaves it before its write: one cut off by a
    /// cancelled call is finished by the process's next read or write. When stdin is gone the
    /// rest is dropped: the exit is read next.
    async fn flush(&mut self) {
        while let Some(line) = self.outbox.pop_front() {
            if self.client.process().send_line(&line).await.is_err() {
                self.outbox.clear();
                return;
            }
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
    /// Not `RpcClient::call`: that reads with `next_message`, which does not see the
    /// process end while something it started holds stdout (K111).
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        on_update: &mut (dyn FnMut(&Value) + Send),
    ) -> Result<Result<Value, RpcError>, DriverError> {
        // When agy cannot be written to, it has exited or is about to: its exit is read below.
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

    /// Sends `session/prompt` with `prompt` (its text as it is) and keeps its id. Kept before the
    /// write, because a `next_event` cancelled during it cannot tell whether the line went out.
    /// Puts no event; nothing is kept when the send fails.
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

    /// Sends the `session/prompt` that starts a turn, with its `prompt_id` when its
    /// `PromptTaken` is still to come. Puts no event; no turn runs when the send fails.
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
        // Reply text whose `usage_update` has not come yet belongs to this turn now: its end
        // tells the reply is in.
        self.reply_pending = false;
        // The turn's text is a new message, also when it follows the last one's at once.
        self.updates.end_message();
        let sent = self.send_prompt(prompt, prompt_id).await;
        if sent.is_err() {
            self.running = false;
            self.compacting = false;
            self.starting = None;
        }
        sent
    }

    /// Whether a prompt of `add_prompt` may be written now. agy reads prompts sent close together
    /// out of order unless each waits for the response to the one before the last.
    fn takes_prompt(&self) -> bool {
        !self.compacting && !self.stopping && self.unanswered.len() < 2
    }

    /// Writes a prompt of `add_prompt`: into the running turn, or as a new turn. When the send
    /// fails nothing of it is kept and it puts no event.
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
        // Before the write, as `send_prompt` keeps the id.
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

    /// Writes the waiting prompts agy may have now.
    async fn send_waiting(&mut self) {
        while self.takes_prompt()
            && let Some(added) = self.waiting.pop_front()
        {
            if self.send_added(&added).await.is_err() {
                // The exit is read next, which tells it was never sent.
                self.waiting.push_front(added);
                return;
            }
        }
    }

    /// Takes in the response to the turn's `session/prompt` `sent`; `last` when none was sent
    /// after it.
    fn prompt_answered(&mut self, sent: Sent, last: bool, result: Result<Value, RpcError>) {
        if let Err(e) = &result
            && let Some(id) = sent.prompt_id
            && (self.reading.remove(&id) || self.forget_start(&id))
        {
            self.queue.push_back(SessionEvent::PromptDropped {
                prompt_id: id,
                reason: Some(e.message.clone()),
            });
            // The turn goes on with the prompt before it, or with the next one.
            if !self.unanswered.is_empty() || (!self.waiting.is_empty() && !self.stopping) {
                return;
            }
        }
        if last {
            self.end_turn(turn_end(result));
        }
    }

    /// Ends the turn, with the events of what ends with it before `TurnEnded`. The prompts still
    /// waiting then are those given while agy compacted or after a stop: `send_waiting` starts a
    /// new turn with them unless they are dropped here.
    fn end_turn(&mut self, end: TurnEnd) {
        self.running = false;
        self.stopping = false;
        self.unanswered.clear();
        let compacted = std::mem::take(&mut self.compacting);
        if compacted {
            // agy tells nothing of the compaction itself: it went well when its turn did, and
            // only `end_turn` is `Done` (PRD-21 decision 19).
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

    /// Queues that agy read the prompts `ids`.
    fn read(&mut self, ids: Vec<String>, mid_turn: bool) {
        self.queue
            .extend(ids.into_iter().map(|prompt_id| SessionEvent::PromptTaken {
                prompt_id,
                mid_turn,
            }));
    }

    /// agy has read the turn's first prompt, and with it the deferred ones, which come first.
    fn read_deferred(&mut self) {
        if let Some(starting) = self.starting.take() {
            let mut ids = std::mem::take(&mut self.deferred);
            ids.extend(starting.prompt_id);
            self.read(ids, false);
        }
    }

    /// agy refused the prompt that started the turn; whether `PromptTaken` was still to come for
    /// it. The deferred ones stay.
    fn forget_start(&mut self, prompt_id: &str) -> bool {
        self.starting.as_mut().is_some_and(|starting| {
            starting
                .prompt_id
                .take_if(|id| id.as_str() == prompt_id)
                .is_some()
        })
    }

    /// Defers what was written to agy and is unread: it cannot be taken back.
    fn defer_unread(&mut self) {
        let start = self.starting.take().and_then(|starting| starting.prompt_id);
        for prompt_id in start.into_iter().chain(self.reading.end_turn()) {
            self.deferred.push(prompt_id.clone());
            self.queue
                .push_back(SessionEvent::PromptDeferred { prompt_id });
        }
    }

    /// Drops the prompts not written to agy: it will never read them.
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

    /// Takes in one message read while the session runs.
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
                    // The caller may have stopped waiting: then nobody reads it.
                    let _ = reply.send(listed);
                }
                // Any other response (`session/close`) is not waited for.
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

    /// Where the waiting request `request_id` is in `requests`.
    fn asked_at(&self, request_id: &str) -> Result<usize, DriverError> {
        self.requests
            .iter()
            .position(|asked| asked.request_id == request_id)
            .ok_or_else(|| DriverError::Protocol(format!("no pending request {request_id}")))
    }

    /// Answers the waiting request at `at` with `outcome` and closes it as answered.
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

    /// Hands out a `session/request_permission` as a permission request `q<n>` (K19): its
    /// title is the tool call's, its options agy's own, in agy's order (DESIGN-05 I1).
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

    /// Queues the events of one of this session's updates. `user_message_chunk` makes none (the
    /// caller already has the prompt, K19), nor do plans and commands. A tool call that changes
    /// the background work queues `Background` after its own events. Reply text while no turn
    /// runs, then a `usage_update`, queues `ReplyArrived` after that update's `Usage`. An update
    /// that shows agy has read a prompt queues `PromptTaken` before its own events.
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
            // agy switched modes by itself (or confirms a switch): only a change is reported.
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
            // (measured), so an older value would replace the one just picked. The answers to the
            // Hub's own requests tell what is in use (`take_options`).
            // agy 1.5.27 sends its title in the first turn; only a new, non-empty one is told.
            Some("session_info_update") => {
                if let Some(title) = field("title").map(title_as_written)
                    && !title.is_empty()
                    && self.title.as_ref() != Some(&title)
                {
                    self.title = Some(title.clone());
                    // agy cannot tell whose name it is, so `by_user` never changes and
                    // comparing the title alone is comparing the pair.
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

    /// Hands agy's answer to a switch to its [`Reply`]; a switch that took effect becomes the
    /// current mode or model and an event, after the reply (K104).
    fn switched(&mut self, reply: ReplySender, switch: Switch, result: Result<Value, RpcError>) {
        match result {
            Err(e) => {
                // The caller may have stopped waiting: then nobody reads it.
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

    /// Takes in the model and the effort of the answer to a `session/set_config_option`, which
    /// has every option as it is after the switch: agy picks another effort by itself when the
    /// new model does not have the one in use.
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

    /// Sends `session/set_config_option` for the option `id` of `category`.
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

    /// Sends a `session/set_*` request whose answer comes back through `next_event`; returns
    /// its [`Reply`] at once.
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

/// Now, in Unix milliseconds.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The mode every session starts in.
const AUTO_MODE: &str = "auto";

/// Starts `agy acp` in `spec.cwd` for a new session or to go on with `spec.resume`: see
/// [`hub_agent_base::session::SessionDriver::start`]. Keeps no timer: the caller bounds the wait.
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
    // Every session starts in auto mode, whatever agy's own settings say. Switched before
    // `Ready`, so the mode shown is the one in use from the start; agy refusing it (a version
    // without the mode) leaves agy's own.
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

/// What agy's `initialize` declares it takes of what the Hub adds to a session (its
/// `agentCapabilities`, camelCase keys only; agy 1.5.27 also sends snake_case copies).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct McpCapabilities {
    /// `mcpCapabilities.http` is `true`: agy takes an MCP server over HTTP.
    http: bool,
    /// `sessionCapabilities` has `additionalDirectories` (whatever its value).
    dirs: bool,
    /// `_meta.antigravity.systemPrompt.append` is `true`.
    guide: bool,
}

impl McpCapabilities {
    /// Read from the `initialize` result.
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

/// The Hub's MCP endpoint as this agy takes it: what `session/new` and `session/load` add.
///
/// - Only when `initialize` declares an MCP server over HTTP (ADR-24-7); without it nothing is
///   added at all (no server, no guide, no folders), silently: `hub-agent` has no log.
/// - The draft folders go in `additionalDirectories` when declared (ADR-24-8), not as
///   `agy acp --add-dir`: the process is spawned before `initialize`, and a version that does
///   not know the flag would not start at all.
/// - The guide goes in `session/new`'s `_meta.antigravity.systemPrompt.append` when declared;
///   `session/load` does not send it: agy keeps it with the session (ADR-24-2).
/// - The server is added to the user's own MCP servers, which stay.
struct Mount<'a> {
    mcp: &'a AgentMcpSpec,
    caps: McpCapabilities,
}

impl<'a> Mount<'a> {
    /// `None` when the Hub gave no endpoint or agy takes no MCP server over HTTP.
    fn of(mcp: Option<&'a AgentMcpSpec>, caps: McpCapabilities) -> Option<Mount<'a>> {
        mcp.filter(|_| caps.http).map(|mcp| Mount { mcp, caps })
    }

    /// `"mcpServers"` (and `"additionalDirectories"`, and with `guide` the `"_meta"`) into
    /// `params`.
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

/// Adds `folders` to the `additionalDirectories` in `params`, after those already there.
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

/// `session/new`, with the Hub's MCP endpoint and guide when `mount`, and with `folders`: the
/// new session's id and the result.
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

/// `session/load`, with the Hub's MCP endpoint (not the guide) when `mount`, and with `folders`:
/// the result, and the replay of this session folded into items.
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
                    // The waiting `Reply`s see their sender dropped: exited.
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

    /// Sends `session/prompt` and does not wait: its response, which comes after the turn's
    /// updates, ends the turn. `turn_started` follows the write (DESIGN-05 K118).
    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        self.start_turn(prompt, None, false).await?;
        self.queue.push_back(SessionEvent::TurnStarted {});
        Ok(())
    }

    /// Sends another `session/prompt`, which agy takes while it works, or keeps the prompt until
    /// it may be sent: one at a time (see `takes_prompt`), and none while agy compacts or stops.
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

    /// agy runs `/compact` itself when it comes as a prompt, so the command is sent as one,
    /// its text as the user would type it. agy sends no sign of a compaction starting or
    /// ending: it is a turn like any other, and the compaction went well when that turn ended
    /// with `end_turn` (PRD-21 decision 19). Puts `turn_started` and `compact_started`; the
    /// turn's response puts `compact_ended`, then `turn_ended`.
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

    /// As ACP has it: each permission request still waiting is answered `cancelled` (and
    /// closed), then the notification `session/cancel` is sent. It has no response, so the
    /// [`Reply`] is `Ok` at once (K128); agy then ends the turn with `stopReason: cancelled`.
    /// The prompts not written yet are dropped here; what becomes of those agy has is told when
    /// the turn ends, as it may have finished by itself just before.
    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        // Answers to agy's other requests go first, as they were read first.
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
        // The receiver is held here, so the send cannot fail.
        let _ = reply.send(Ok(()));
        Ok(receiver)
    }

    /// Answers a permission request with the option picked. Only an option the request
    /// offered is sent: anything else would be an answer agy never gave.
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

    async fn refuse(&mut self, request_id: &str, _words: &str) -> Result<(), DriverError> {
        let at = self.asked_at(request_id)?;
        let outcome = match &self.requests[at].reject {
            Some(id) => json!({"outcome": "selected", "optionId": id}),
            None => json!({"outcome": "cancelled"}),
        };
        self.respond(at, outcome, REPLIED.to_string()).await
    }

    /// Sends `session/set_config_option`, or `session/set_model` to an agy without config
    /// options; refused without sending when agy listed no models (K33).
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

    /// Sends `session/set_mode`.
    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let params = json!({"sessionId": self.session_id, "modeId": mode});
        self.send_switch("session/set_mode", params, Switch::Mode(mode.to_string()))
            .await
    }

    /// Sends `session/set_config_option`; refused without sending when the model has no effort.
    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let Some(id) = self.effort.option.clone() else {
            return Err(DriverError::Rejected(
                "this model has no effort to switch".to_string(),
            ));
        };
        self.send_option(&id, EFFORT, effort).await
    }

    /// Sends `session/list` for the session's folder; agy answers it during a turn too.
    async fn list_existing(&mut self) -> Result<Option<ListReply>, DriverError> {
        let params = json!({"cwd": self.cwd.to_string_lossy()});
        let (reply, receiver) = tokio::sync::oneshot::channel();
        let id = self.client.request("session/list", params).await?;
        self.listings.insert(id, reply);
        Ok(Some(receiver))
    }

    /// Sends `session/close` (its response is not waited for), then closes stdin.
    async fn close(&mut self) {
        let params = json!({"sessionId": self.session_id});
        // Not sent means agy has ended or is ending: its exit is read next either way.
        let _ = self.client.request("session/close", params).await;
        self.client.process().close_stdin();
    }

    fn kill(&mut self) {
        self.client.kill();
    }
}
