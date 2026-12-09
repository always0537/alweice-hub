//! The actor of one running session (DESIGN-05 I4): a task that owns the CLI's
//! [`LiveSession`], waits in one `select!` for its events and for commands, folds the events into
//! the conversation it keeps in memory, and sends them as `session.*` messages. Commands are
//! handled one at a time, in the order they come; waiting for the agent's answer to one never
//! stops the events.

use std::collections::{HashSet, VecDeque};

use hub_agent::session::{
    Choice, DriverError, Folder, Item, LiveSession, Request, RequestOutcome, SessionEvent,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};

use super::live::{Counters, EndedBy, EndedInfo, Entry};
use super::{Queued, SessionError, SessionState, Sessions, db};

/// What a running session is asked to do.
pub(super) enum Command {
    /// Queues a prompt; answers its queue id.
    Prompt {
        text: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// The content as it is now.
    Items { reply: oneshot::Sender<Snapshot> },
}

/// A running session's content, taken at once with the `seq` of the last message it sent.
pub(super) struct Snapshot {
    pub items: Vec<Item>,
    pub pending: Vec<Request>,
    pub queued: Vec<Queued>,
    pub turn_running: bool,
    pub seq: u64,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub models: Vec<Choice>,
    pub modes: Vec<Choice>,
}

/// A request of the agent not closed yet.
struct Open {
    /// As the agent sent it (its own id).
    request: Request,
    #[allow(dead_code)] // Read once requests can be answered.
    answered: bool,
}

pub(super) struct Actor {
    sessions: Sessions,
    id: String,
    live: Box<dyn LiveSession>,
    commands: mpsc::UnboundedReceiver<Command>,
    /// Dropped when the actor is done, which wakes whoever waits for the end.
    _ended: watch::Sender<()>,
    generation: u32,
    /// The number of the last prompt.
    prompts: u64,
    /// The content before a resumed session went on.
    history: Vec<Item>,
    folder: Folder,
    /// The agent's requests not closed yet, oldest first.
    open: Vec<Open>,
    /// The agent's ids of the requests closed in this generation.
    closed: HashSet<String>,
    queue: VecDeque<Queued>,
    turn_running: bool,
    models: Vec<Choice>,
    modes: Vec<Choice>,
    model: Option<String>,
    mode: Option<String>,
    state: SessionState,
    ended_by: EndedBy,
}

impl Actor {
    pub(super) fn new(
        sessions: Sessions,
        id: String,
        _agent_id: String,
        live: Box<dyn LiveSession>,
        commands: mpsc::UnboundedReceiver<Command>,
        ended: watch::Sender<()>,
        counters: Counters,
    ) -> Actor {
        Actor {
            sessions,
            id,
            live,
            commands,
            _ended: ended,
            generation: counters.generation,
            prompts: counters.prompts,
            history: Vec::new(),
            folder: Folder::new(),
            open: Vec::new(),
            closed: HashSet::new(),
            queue: VecDeque::new(),
            turn_running: false,
            models: Vec::new(),
            modes: Vec::new(),
            model: None,
            mode: None,
            state: SessionState::Running,
            ended_by: EndedBy::Agent,
        }
    }

    pub(super) async fn run(mut self) {
        // The start's events come first (`history` when resumed, then `ready`), so
        // `session.state` goes out before any command is taken.
        loop {
            match self.live.next_event().await {
                None => return self.finish(None).await,
                Some(SessionEvent::Exited { reason }) => return self.finish(reason).await,
                Some(event @ SessionEvent::Ready { .. }) => {
                    self.on_event(event).await;
                    break;
                }
                Some(event) => self.on_event(event).await,
            }
        }
        loop {
            tokio::select! {
                event = self.live.next_event() => match event {
                    None => return self.finish(None).await,
                    Some(SessionEvent::Exited { reason }) => return self.finish(reason).await,
                    Some(event) => self.on_event(event).await,
                },
                Some(command) = self.commands.recv() => self.on_command(command).await,
            }
        }
    }

    /// Sends a message about this session.
    fn publish(&self, kind: &str, data: Value) {
        self.sessions.publish(kind, Some(&self.id), data);
    }

    /// The id the API shows for the agent's request id: with the generation prefix (K105).
    fn shown_id(&self, request_id: &str) -> String {
        format!("g{}-{request_id}", self.generation)
    }

    fn publish_state(&self) {
        self.publish(
            "session.state",
            json!({
                "state": self.state,
                "models": self.models,
                "modes": self.modes,
                "model": self.model,
                "mode": self.mode,
            }),
        );
    }

    /// Sets running or waiting from the open requests; sends `session.state` when it changed.
    fn update_state(&mut self) {
        let state = if self.open.is_empty() {
            SessionState::Running
        } else {
            SessionState::Waiting
        };
        if state == self.state {
            return;
        }
        self.state = state;
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.state = state;
        }
        self.publish_state();
    }

    /// Sends a driver event as `session.<type>`, with the request id prefixed.
    fn forward(&self, event: &SessionEvent) {
        let Ok(value) = serde_json::to_value(event) else {
            return;
        };
        let kind = value["type"].as_str().unwrap_or_default().to_string();
        let mut data = value.get("data").cloned().unwrap_or_else(|| json!({}));
        if let Some(id) = data.get("requestId").and_then(Value::as_str) {
            data["requestId"] = json!(self.shown_id(id));
        }
        self.publish(&format!("session.{kind}"), data);
    }

    async fn on_event(&mut self, event: SessionEvent) {
        self.folder.push_event(&event);
        match &event {
            SessionEvent::History { items } => {
                self.history = items.clone();
                return;
            }
            SessionEvent::Ready {
                models,
                model,
                modes,
                mode,
                ..
            } => {
                self.models = models.clone();
                self.model = model.clone();
                self.modes = modes.clone();
                self.mode = mode.clone();
                self.publish_state();
                return;
            }
            SessionEvent::Exited { .. } => return,
            _ => {}
        }
        match &event {
            SessionEvent::Request(request) => {
                self.open
                    .retain(|open| open.request.request_id != request.request_id);
                self.open.push(Open {
                    request: request.clone(),
                    answered: false,
                });
                self.forward(&event);
                self.update_state();
            }
            SessionEvent::RequestClosed { request_id, .. } => {
                self.open
                    .retain(|open| open.request.request_id != *request_id);
                self.closed.insert(request_id.clone());
                self.forward(&event);
                self.update_state();
            }
            SessionEvent::TurnStarted {} => {
                self.turn_running = true;
                self.forward(&event);
            }
            SessionEvent::TurnEnded(_) => {
                self.turn_running = false;
                self.forward(&event);
                self.touch(None).await;
                self.send_next().await;
            }
            SessionEvent::ModelChanged { model } => {
                self.model = Some(model.clone());
                self.forward(&event);
            }
            SessionEvent::ModeChanged { mode } => {
                self.mode = Some(mode.clone());
                self.forward(&event);
            }
            SessionEvent::Title { title } => {
                self.forward(&event);
                self.touch(Some(title.clone())).await;
            }
            _ => self.forward(&event),
        }
    }

    /// Stores the time (and a new title) of the session and sends `session.updated`.
    async fn touch(&mut self, title: Option<String>) {
        let (id, now) = (self.id.clone(), self.sessions.clock.now());
        let stored = self
            .sessions
            .with_db(move |conn| db::update(conn, &id, title.as_deref(), Some(now)))
            .await;
        let view = match stored {
            Ok(row) => self.sessions.view(row).await,
            Err(e) => Err(e),
        };
        match view {
            Ok(view) => self.publish(
                "session.updated",
                serde_json::to_value(view).unwrap_or_default(),
            ),
            Err(e) => self
                .sessions
                .log
                .error(&format!("Couldn't update session {}: {e}", self.id)),
        }
    }

    async fn on_command(&mut self, command: Command) {
        match command {
            Command::Prompt { text, reply } => {
                let _ = reply.send(self.prompt(text).await);
            }
            Command::Items { reply } => {
                let _ = reply.send(self.snapshot());
            }
        }
    }

    /// Queues a prompt, and sends it at once when no turn runs (decision 3, K22).
    async fn prompt(&mut self, text: String) -> Result<String, SessionError> {
        self.prompts += 1;
        let queue_id = format!("p{}", self.prompts);
        self.publish(
            "session.prompt_queued",
            json!({"queueId": queue_id, "text": text}),
        );
        let queued = Queued {
            queue_id: queue_id.clone(),
            text,
        };
        if self.turn_running || !self.queue.is_empty() {
            self.queue.push_back(queued);
            return Ok(queue_id);
        }
        self.send(queued).await.map(|()| queue_id)
    }

    /// Sends the next queued prompt, when there is one.
    async fn send_next(&mut self) {
        while !self.turn_running {
            let Some(queued) = self.queue.pop_front() else {
                return;
            };
            if self.send(queued).await.is_ok() {
                return;
            }
        }
    }

    /// Sends a prompt to the agent, as it was typed. When the CLI has ended it stays in the queue
    /// (the end drops it); when the agent refuses it, it is dropped now.
    async fn send(&mut self, queued: Queued) -> Result<(), SessionError> {
        match self.live.prompt(&queued.text).await {
            Ok(()) => {
                self.publish(
                    "session.user_message",
                    json!({"queueId": queued.queue_id, "text": queued.text}),
                );
                self.folder.push_user(&queued.text, true);
                self.turn_running = true;
                Ok(())
            }
            Err(DriverError::Exited) => {
                self.queue.push_front(queued);
                Ok(())
            }
            Err(e) => {
                self.drop_prompt(queued);
                Err(self.command_error(e))
            }
        }
    }

    fn drop_prompt(&mut self, queued: Queued) {
        self.publish(
            "session.prompt_dropped",
            json!({"queueId": queued.queue_id}),
        );
        self.folder.push_user(&queued.text, false);
    }

    /// A driver error of a command after the start (K34).
    fn command_error(&self, err: DriverError) -> SessionError {
        match err {
            DriverError::Exited => SessionError::SessionEnded,
            DriverError::Rejected(reason) | DriverError::Protocol(reason) => {
                SessionError::AgentRejected(reason)
            }
            other => {
                let reason = super::driver_reason(&other);
                self.sessions
                    .log
                    .error(&format!("Session {}: {reason}", self.id));
                SessionError::Internal(reason)
            }
        }
    }

    fn snapshot(&self) -> Snapshot {
        let mut items = self.history.clone();
        items.extend(self.folder.items());
        let pending = self
            .open
            .iter()
            .map(|open| Request {
                request_id: self.shown_id(&open.request.request_id),
                ..open.request.clone()
            })
            .collect();
        Snapshot {
            items,
            pending,
            queued: self.queue.iter().cloned().collect(),
            turn_running: self.turn_running,
            seq: self.sessions.seq(),
            model: self.model.clone(),
            mode: self.mode.clone(),
            models: self.models.clone(),
            modes: self.modes.clone(),
        }
    }

    /// The end of the CLI, whatever ended it (K22): the prompts not sent are dropped, the
    /// requests still open are cancelled, then the session is ended and `session.updated` says
    /// so.
    async fn finish(mut self, reason: Option<String>) {
        while let Some(queued) = self.queue.pop_front() {
            self.drop_prompt(queued);
        }
        for open in std::mem::take(&mut self.open) {
            let event = SessionEvent::RequestClosed {
                request_id: open.request.request_id.clone(),
                outcome: RequestOutcome::Cancelled,
                label: None,
            };
            self.folder.push_event(&event);
            self.forward(&event);
        }
        self.commands.close();
        let exit_reason = match self.ended_by {
            EndedBy::Agent => reason,
            EndedBy::User => None,
        };
        let key = self.id.clone();
        let row = self
            .sessions
            .with_db(move |conn| db::find(conn, &key))
            .await;
        let view = match row {
            Ok(Some(row)) => match self.sessions.facts_of(&row).await {
                Ok(facts) => Some(row.view(SessionState::Ended, exit_reason.clone(), &facts)),
                Err(_) => None,
            },
            _ => None,
        };
        let mut live = self.sessions.live();
        live.entries.remove(&self.id);
        live.ended.insert(
            self.id.clone(),
            EndedInfo {
                by: self.ended_by,
                exit_reason,
            },
        );
        live.counters.entry(self.id.clone()).or_default().prompts = self.prompts;
        if let Some(view) = view {
            let data = serde_json::to_value(view).unwrap_or_default();
            self.sessions
                .publish("session.updated", Some(&self.id), data);
        }
    }
}
