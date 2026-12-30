//! The actor of one running session (DESIGN-05 I4): a task that owns the CLI's
//! [`LiveSession`], waits in one `select!` for its events and for commands, folds the events into
//! the conversation it keeps in memory, and sends them as `session.*` messages. Commands are
//! handled one at a time, in the order they come; waiting for the agent's answer to one never
//! stops the events.
//!
//! A prompt goes to the agent at once, also while a turn runs (PRD-49). What becomes of it then
//! is the adapter's to say, prompt by prompt (`prompt_taken`, `prompt_dropped`,
//! `prompt_deferred`): nothing is concluded here from a turn that ended or a Stop that worked.
//!
//! The Hub's own commands (PRD-21) are numbered with the prompts, but wait in a queue until no
//! turn runs and no prompt is unread. They leave no `Not sent` item when dropped, never title a
//! session, and an `exclusive` one can be a 409; all of it follows the command's `CommandSpec`,
//! never its name.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use hub_agent_base::session::command::{spec_of, text_of};
use hub_agent_base::session::{
    Answer, BackgroundItem, Choice, DriverError, ExistingSession, Folder, HubCommand, Item,
    LiveSession, Mail, PICTURE_TITLE, Prompt, REPLIED, Reply, Request, RequestOutcome,
    SessionEvent, TurnEnd, WordsFrom, with_notes,
};
use hub_base::caller::new_owner;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::live::{Counters, END_GRACE, EndedBy, EndedInfo, Entry};
use super::reports::{FOR_QUOTA, StoppedAs, count_of};
use super::team_mail::{KeptWhy, MailEnd};
use super::teams::{Now, TeamMember};
use super::{
    Caller, Launch, NoticeKind, Queued, SessionError, SessionState, SessionView, Sessions, Usage,
    db,
};
use crate::agent_mcp::LaunchTicket;

pub(super) mod asks;
pub(super) mod lead_answers;
pub(super) mod questions;
pub(super) mod team_mail;

use asks::{Ask, HandedBy};
use lead_answers::{LeadAnswer, LeadSaid};
use questions::{Answered, Question, ToolCommand, Unused};
use team_mail::{Carried, Letter, OfTeam};

/// What a running session is asked to do.
pub(super) enum Command {
    Prompt {
        message: Message,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// Queues a Hub command (PRD-21); answers its queue id.
    Run {
        cmd: HubCommand,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// Takes a queued command off the queue, by its queue id, when its spec lets it.
    Cancel {
        queue_id: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Stops the turn and drops the queued commands; answers once the agent did (K128).
    Interrupt {
        by_lead: bool,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Makes the agent read the unread prompts at once; answers once it has read them.
    SendNow {
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Stops one piece of background work, by its id; answers once the agent took it (PRD-20
    /// I3).
    StopTask {
        task_id: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Answers a request, by the id the API shows (`g<n>-<agent's id>`).
    Answer {
        request_id: String,
        answer: Answer,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Refuses a request, by the id the API shows, and gives the agent `text` as a prompt.
    Reply {
        request_id: String,
        text: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Switches the model; answers it once the agent did (K104).
    SetModel {
        model: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    PickModel {
        id_or_name: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// Switches the mode; answers it once the agent did (K104).
    SetMode {
        mode: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// Switches the effort; answers it once the agent did.
    SetEffort {
        effort: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    /// Ends the session: asks the CLI to end, and kills it after `grace` (decision 15).
    End {
        by_lead: bool,
        grace: Duration,
    },
    /// Ends the session as [`Command::End`] does, but as something the user should see: it ends
    /// with `reason` (PRD-58).
    StopForQuota {
        reason: &'static str,
        grace: Duration,
    },
    /// Ends the session as [`Command::End`] does, but only when it was opened new (not resumed)
    /// and nothing was said in it; answers whether it did. One command, so no prompt can come between the check and the end.
    EndIfEmpty {
        reply: oneshot::Sender<bool>,
    },
    /// Asks the agent to take a new name of the session (PRD-30); answers once the agent did.
    Rename {
        title: String,
        reply: oneshot::Sender<Result<LiveRename, SessionError>>,
    },
    ListExisting {
        reply: ListSender,
    },
    /// Makes the session the caller's; answers it with the launch the caller got, if any. A turn
    /// running goes on.
    TakeOver {
        caller: Caller,
        reply: oneshot::Sender<Result<(SessionView, Option<Launch>), SessionError>>,
    },
    SetLead {
        lead: Option<TeamMember>,
        reply: oneshot::Sender<Result<SessionView, SessionError>>,
    },
    LeadAnswers {
        request_id: String,
        given: LeadAnswer,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    HandToUser {
        request_id: String,
        by: HandedBy,
        note: Option<String>,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// About a question of the Hub's own.
    Tool(ToolCommand),
    /// The content as it is now.
    Items {
        reply: oneshot::Sender<Snapshot>,
    },
}

pub(super) struct Message {
    pub text: String,
    pub pictures: Vec<String>,
    pub sender: Sender,
    pub given: Prompt,
    pub of_team: Option<OfTeam>,
}

pub(super) enum Sender {
    User,
    Hub,
    Session(Box<Mail>),
}

impl Message {
    pub fn mail(mail: Mail) -> Message {
        Message {
            text: mail.text.clone(),
            pictures: Vec::new(),
            given: Prompt::from(mail.to_prompt().as_str()),
            sender: Sender::Session(Box::new(mail)),
            of_team: None,
        }
    }

    pub fn of_team(id: String, mail: Mail) -> Message {
        Message {
            of_team: Some(OfTeam { id, again: false }),
            ..Message::mail(mail)
        }
    }

    fn is_hub_news(&self) -> bool {
        matches!(&self.sender, Sender::Session(mail) if mail.hub.is_some())
    }

    fn is_command_of_user(&self) -> bool {
        matches!(self.sender, Sender::User) && self.given.text.starts_with('/')
    }

    fn said_by_user(&self) -> Option<String> {
        match self.sender {
            Sender::User if self.text.is_empty() => Some(PICTURE_TITLE.to_string()),
            Sender::User => Some(self.text.clone()),
            Sender::Hub | Sender::Session(_) => None,
        }
    }
}

/// What a listing asked of the agent is answered through: `None` when the agent gave no list,
/// whatever the reason, and its driver must be asked instead.
type ListSender = oneshot::Sender<Option<Vec<ExistingSession>>>;

/// How long the agent has to answer an interrupt, a switch, a stop or a listing (K32).
const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

/// How long the agent has to read the unread prompts before `send_now` is forced: once the step
/// it is in has moved to the background it reads them within a second, so after this the step is
/// one that cannot be moved.
const FORCE_AFTER: Duration = Duration::from_secs(2);

/// How long the agent has to read the unread prompts, from the request on.
const SEND_NOW_TIMEOUT: Duration = Duration::from_secs(10);

/// A command waiting for the agent's answer, for up to [`REPLY_TIMEOUT`].
type Wait = Pin<Box<dyn Future<Output = Over> + Send>>;

/// A [`Wait`] that is over: whom to answer, and the agent's answer (see [`answer_of`]).
enum Over {
    Reply(Then, Option<Result<(), DriverError>>),
    List(
        ListSender,
        Option<Result<Vec<ExistingSession>, DriverError>>,
    ),
}

/// The agent's answer: `None` when it did not come within [`REPLY_TIMEOUT`]; a sender that was
/// dropped is `Exited`.
async fn answer_of<T>(
    answer: oneshot::Receiver<Result<T, DriverError>>,
) -> Option<Result<T, DriverError>> {
    tokio::time::timeout(REPLY_TIMEOUT, answer)
        .await
        .ok()
        .map(|answer| answer.unwrap_or(Err(DriverError::Exited)))
}

/// What a command waiting for a [`Reply`] answers once that is over.
enum Then {
    Interrupt(oneshot::Sender<Result<(), SessionError>>),
    /// The `send_now` of [`Sending::number`], forced or not.
    SendNow {
        number: u64,
        force: bool,
    },
    /// A stop of one piece of background work.
    StopTask(oneshot::Sender<Result<(), SessionError>>),
    /// What was asked for, and the switch it was (`set_model`, `set_mode`, `set_effort`).
    Switch(
        String,
        &'static str,
        oneshot::Sender<Result<String, SessionError>>,
    ),
    Rename(oneshot::Sender<Result<LiveRename, SessionError>>),
}

/// The first wait that is over, taken out of `waits`.
fn wait_any(waits: &mut Vec<Wait>) -> impl Future<Output = Over> + '_ {
    std::future::poll_fn(move |cx| {
        for index in 0..waits.len() {
            if let Poll::Ready(over) = waits[index].as_mut().poll(cx) {
                drop(waits.remove(index));
                return Poll::Ready(over);
            }
        }
        Poll::Pending
    })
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
    pub efforts: Vec<Choice>,
    pub effort: Option<String>,
    pub usage: Option<Usage>,
    pub sending_now: bool,
    pub can_send_now: bool,
}

/// The agent being made to read its unread prompts.
struct Sending {
    /// Tells it from the ones before, whose answers may still come.
    number: u64,
    /// The prompts unread when it was asked for and still unread, by queue id.
    batch: Vec<String>,
    replies: Vec<oneshot::Sender<Result<(), SessionError>>>,
    /// When to force it; `None` once that was done or ruled out.
    force_at: Option<Instant>,
    give_up_at: Instant,
}

/// A request not closed yet.
struct Open {
    /// As the agent sent it (its own id).
    request: Request,
    asker: Asker,
    lead_said: Option<LeadSaid>,
}

enum Asker {
    Agent {
        /// Answered through the Hub; closed once the agent says so.
        answered: bool,
    },
    Hub(Question),
}

pub(super) struct Actor {
    sessions: Sessions,
    id: String,
    /// The agent the session belongs to (for the quota service).
    agent_id: String,
    live: Box<dyn LiveSession>,
    /// A moment just before the CLI was started (for the quota service).
    started_at: Instant,
    commands: mpsc::UnboundedReceiver<Command>,
    /// Dropped when the actor is done, which wakes whoever waits for the end.
    _ended: watch::Sender<()>,
    generation: u32,
    /// The number of the last prompt.
    prompts: u64,
    /// The content before a resumed session went on; `None` for a session opened new.
    history: Option<Vec<Item>>,
    folder: Folder,
    /// The requests not closed yet, oldest first.
    open: Vec<Open>,
    asks: Vec<Ask>,
    /// The number of the Hub's last question.
    questions: u64,
    /// The answers to its questions that no call has used yet.
    unused: Vec<Unused>,
    /// The ids of the requests closed in this generation, without its prefix.
    closed: HashSet<String>,
    /// The prompts handed to the agent that it has not read yet, oldest first.
    unread: Vec<Queued>,
    /// The prompts the agent could not take back: it reads them with the next `prompt`.
    deferred: Vec<Queued>,
    /// The prompt sent while some were `deferred`: the agent reads those first, so it shows as
    /// the user's message only after them.
    held: Option<Queued>,
    /// The Hub commands not sent yet.
    queue: VecDeque<Queued>,
    turn_running: bool,
    /// Between `compact_started` and `compact_ended`, whoever started the compaction.
    compacting: bool,
    sending: Option<Sending>,
    /// The number of the last [`Sending`].
    sendings: u64,
    /// The Stops the agent has not answered yet.
    stops: usize,
    /// The names of the `exclusive` commands handed to the agent in the turn running now
    /// (cleared when it ends).
    in_flight: HashSet<&'static str>,
    /// The work running in the background, as the agent reported it last.
    background: Vec<BackgroundItem>,
    models: Vec<Choice>,
    modes: Vec<Choice>,
    model: Option<String>,
    mode: Option<String>,
    /// The efforts of the model in use.
    efforts: Vec<Choice>,
    effort: Option<String>,
    /// The context usage the agent reported last.
    usage: Option<Usage>,
    state: SessionState,
    ended_by: EndedBy,
    stopped_for_quota: Option<&'static str>,
    is_worker: bool,
    stopping: bool,
    stop_is_leads: bool,
    end_is_leads: bool,
    reading: Vec<String>,
    left_with_agent: Vec<String>,
    to_give_again: Vec<Letter>,
    /// Commands waiting for the agent's answer.
    waits: Vec<Wait>,
    /// Asked to end: commands other than `Items` are refused.
    ending: bool,
    /// When the CLI is killed if it has not ended by then.
    kill_at: Option<Instant>,
    stopped_at: Option<Instant>,
    /// This start got to `ready`: a CLI that ends before it marks nothing (it failed to start,
    /// which the user sees at once).
    ready: bool,
    /// The launch ticket of this start of the agent: dropped when the agent ends, which revokes
    /// its key (PRD-24 I6).
    launch: Option<LaunchTicket>,
}

impl Actor {
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a part of the session the actor takes over"
    )]
    pub(super) fn new(
        sessions: Sessions,
        id: String,
        agent_id: String,
        live: Box<dyn LiveSession>,
        started_at: Instant,
        launch: Option<LaunchTicket>,
        commands: mpsc::UnboundedReceiver<Command>,
        ended: watch::Sender<()>,
        counters: Counters,
    ) -> Actor {
        Actor {
            sessions,
            id,
            agent_id,
            live,
            started_at,
            commands,
            _ended: ended,
            generation: counters.generation,
            prompts: counters.prompts,
            history: None,
            folder: Folder::new(),
            open: Vec::new(),
            asks: Vec::new(),
            questions: 0,
            unused: Vec::new(),
            closed: HashSet::new(),
            unread: Vec::new(),
            deferred: Vec::new(),
            held: None,
            queue: VecDeque::new(),
            turn_running: false,
            compacting: false,
            sending: None,
            sendings: 0,
            stops: 0,
            in_flight: HashSet::new(),
            background: Vec::new(),
            models: Vec::new(),
            modes: Vec::new(),
            model: None,
            mode: None,
            efforts: Vec::new(),
            effort: None,
            usage: None,
            state: SessionState::Running,
            ended_by: EndedBy::Agent,
            stopped_for_quota: None,
            is_worker: false,
            stopping: false,
            stop_is_leads: false,
            end_is_leads: false,
            reading: Vec::new(),
            left_with_agent: Vec::new(),
            to_give_again: Vec::new(),
            waits: Vec::new(),
            ending: false,
            kill_at: None,
            stopped_at: None,
            ready: false,
            launch,
        }
    }

    pub(super) async fn run(mut self) {
        self.left_with_agent = self.sessions.mail_with_agent(&self.id);
        // The start's events come first (`history` when resumed, then `ready`), so
        // `session.state` goes out before any command is taken.
        loop {
            match self.live.next_event().await {
                None => {
                    self.is_worker = self.sessions.worker_runs(&self.id).await;
                    return self.finish(None).await;
                }
                Some(SessionEvent::Exited { reason }) => {
                    self.is_worker = self.sessions.worker_runs(&self.id).await;
                    return self.finish(reason).await;
                }
                Some(event @ SessionEvent::Ready { .. }) => {
                    self.on_event(event).await;
                    self.is_worker = self.sessions.worker_runs(&self.id).await;
                    self.ready = true;
                    break;
                }
                Some(event) => self.on_event(event).await,
            }
        }
        loop {
            self.show_work();
            let send_now_due = self.send_now_due();
            tokio::select! {
                event = self.live.next_event() => match event {
                    None => return self.finish(None).await,
                    Some(SessionEvent::Exited { reason }) => return self.finish(reason).await,
                    Some(event) => self.on_event(event).await,
                },
                Some(command) = self.commands.recv() => self.on_command(command).await,
                over = wait_any(&mut self.waits), if !self.waits.is_empty() => match over {
                    Over::Reply(then, result) => self.on_reply(then, result),
                    Over::List(reply, result) => {
                        let _ = reply.send(self.listed(result));
                    }
                },
                () = tokio::time::sleep_until(self.kill_at.unwrap_or_else(Instant::now)),
                    if self.kill_at.is_some() =>
                {
                    self.kill_at = None;
                    self.live.kill();
                }
                () = tokio::time::sleep_until(send_now_due.unwrap_or_else(Instant::now)),
                    if send_now_due.is_some() => self.on_send_now_due().await,
                () = tokio::time::sleep_until(self.stopped_at.unwrap_or_else(Instant::now)),
                    if self.stopped_at.is_some() =>
                {
                    self.sessions.live().wait_no_longer_for(&self.id);
                }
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

    fn shown(&self, request: &Request) -> Request {
        Request {
            request_id: self.shown_id(&request.request_id),
            ..request.clone()
        }
    }

    fn publish_state(&self) {
        self.publish(
            "session.state",
            json!({
                "state": self.state,
                "turnRunning": self.turn_running,
                "background": self.background,
                "models": self.models,
                "modes": self.modes,
                "model": self.model,
                "mode": self.mode,
                "efforts": self.efforts,
                "effort": self.effort,
            }),
        );
    }

    /// Sets whether a turn runs; when it changed, writes it to the handle (for the list) and
    /// sends `session.state`.
    fn set_turn_running(&mut self, running: bool) {
        if running == self.turn_running {
            return;
        }
        self.turn_running = running;
        if running {
            self.stopping = false;
        }
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.turn_running = running;
        }
        self.publish_state();
    }

    /// Sets the work running in the background; when it changed, writes it to the handle (for
    /// the list) and sends `session.state`.
    fn set_background(&mut self, items: Vec<BackgroundItem>) {
        if items == self.background {
            return;
        }
        self.background = items;
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.background = self.background.clone();
        }
        self.publish_state();
    }

    fn show_work(&mut self) {
        let mut live = self.sessions.live();
        if let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) {
            handle.compacting = self.compacting;
            handle.has_unread =
                !self.unread.is_empty() || self.held.is_some() || !self.queue.is_empty();
        }
        self.stopped_at = if live.waited_for_without_work(&self.id) {
            self.stopped_at
                .or_else(|| Some(Instant::now() + self.sessions.stopped_after))
        } else {
            None
        };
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
        // Entering waiting: the first request open (PRD-25 decision 19).
        if state == SessionState::Waiting && !self.is_worker {
            self.sessions.notify(&self.id, NoticeKind::NeedsYou);
        }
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
        if let SessionEvent::TurnEnded(_) = event {
            // Before the notice the end of the turn may add.
            self.release_held().await;
        }
        let event = self.with_what_the_lead_said(event);
        self.folder.push_event(&event);
        match &event {
            SessionEvent::History { items } => {
                // Only a resume brings a history.
                self.history = Some(items.clone());
                return;
            }
            SessionEvent::Ready {
                models,
                model,
                modes,
                mode,
                efforts,
                effort,
                ..
            } => {
                self.models = models.clone();
                self.model = model.clone();
                self.modes = modes.clone();
                self.mode = mode.clone();
                self.efforts = efforts.clone();
                self.effort = effort.clone();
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
                self.forward(&event);
                self.open_new(Open {
                    request: request.clone(),
                    asker: Asker::Agent { answered: false },
                    lead_said: None,
                });
                self.update_state();
            }
            SessionEvent::RequestClosed {
                request_id,
                outcome,
                label,
                by,
            } => {
                self.open
                    .retain(|open| open.request.request_id != *request_id);
                self.closed.insert(request_id.clone());
                self.forward(&event);
                self.ask_closed(request_id, *outcome, label.as_deref(), *by);
                self.update_state();
            }
            SessionEvent::TurnStarted {} => {
                self.forward(&event);
                self.set_turn_running(true);
            }
            SessionEvent::TurnEnded(end) => {
                // Cancelled here only; nothing is sent to the agent.
                let in_background = !self.background.is_empty();
                let (stay, over) = std::mem::take(&mut self.open)
                    .into_iter()
                    .partition(|open| open.outlives(end, in_background));
                self.open = stay;
                for open in over {
                    self.cancel(&open.request.request_id);
                }
                // `session.turn_ended` goes out before the `session.state` that says no turn runs.
                self.forward(&event);
                self.mail_turn_over(match end {
                    TurnEnd::Done => MailEnd::Done,
                    TurnEnd::Error { .. } => MailEnd::Failed,
                    TurnEnd::Interrupted => MailEnd::Stopped,
                });
                // A result to see; an interrupted turn is none (the user stopped it).
                match end {
                    TurnEnd::Done => self.sessions.result_to_see(&self.id).await,
                    TurnEnd::Error { .. } => self.sessions.attention_failed(&self.id).await,
                    TurnEnd::Interrupted => {}
                }
                self.count_stop(match end {
                    TurnEnd::Done => StoppedAs::Done,
                    TurnEnd::Error { message } => StoppedAs::Failed(message.clone()),
                    TurnEnd::Interrupted => StoppedAs::Interrupted,
                })
                .await;
                self.set_turn_running(false);
                self.compacting = false;
                self.in_flight.clear();
                self.sessions.quotas().turn_ended(&self.agent_id);
                self.update_state();
                self.touch().await;
                self.give_again_after(end).await;
                self.send_next().await;
            }
            SessionEvent::CompactStarted { .. } => {
                self.compacting = true;
                self.forward(&event);
            }
            SessionEvent::CompactEnded { .. } => {
                self.compacting = false;
                self.forward(&event);
            }
            SessionEvent::ModelChanged { model } => {
                self.model = Some(model.clone());
                self.forward(&event);
            }
            SessionEvent::ModeChanged { mode } => {
                self.mode = Some(mode.clone());
                self.forward(&event);
            }
            SessionEvent::EffortChanged { efforts, effort } => {
                self.efforts = efforts.clone();
                self.effort = effort.clone();
                self.forward(&event);
            }
            SessionEvent::Usage { used, size } => {
                self.usage = Some(Usage {
                    used: *used,
                    size: *size,
                });
                self.forward(&event);
            }
            // Handed to the quota service, not to the browsers (DESIGN-17 I1, I5).
            SessionEvent::Quota { windows, extra } => {
                self.sessions.quotas().observe(
                    &self.agent_id,
                    windows.clone(),
                    *extra,
                    self.started_at,
                );
            }
            // Kept and told through `session.state`, never forwarded as `session.background`
            // (DESIGN-19 I2).
            SessionEvent::Background { items } => self.set_background(items.clone()),
            // A reply the agent sent between turns: a result to see, as a turn that ended
            // (DESIGN-19 I1). Not a turn: the turn state, the queue and the quota service are
            // left alone.
            SessionEvent::ReplyArrived {} => {
                self.stopped_at = None;
                self.sessions.result_to_see(&self.id).await;
                self.count_stop(StoppedAs::Done).await;
                self.touch().await;
            }
            SessionEvent::Title { title, by_user } => {
                self.forward(&event);
                self.take_title(title.clone(), *by_user).await;
            }
            SessionEvent::PromptTaken {
                prompt_id,
                mid_turn,
            } => self.on_taken(prompt_id, *mid_turn).await,
            SessionEvent::PromptDropped { prompt_id, reason } => {
                self.on_dropped(prompt_id, reason.as_deref()).await;
            }
            SessionEvent::PromptDeferred { prompt_id } => self.on_deferred(prompt_id).await,
            _ => self.forward(&event),
        }
    }

    /// The agent read a prompt.
    async fn on_taken(&mut self, prompt_id: &str, mid_turn: bool) {
        if let Some(prompt) = take(&mut self.deferred, prompt_id) {
            self.show_sent(&prompt, mid_turn).await;
            if self.deferred.is_empty() {
                self.release_held().await;
            }
        } else if let Some(prompt) = take(&mut self.unread, prompt_id) {
            // The one held was sent before it.
            self.release_held().await;
            self.show_sent(&prompt, mid_turn).await;
            self.no_longer_unread(prompt_id);
        }
    }

    /// The agent will never read a prompt. May come after the end of the turn it was given in.
    async fn on_dropped(&mut self, prompt_id: &str, reason: Option<&str>) {
        let by_agent = reason.is_some() || !self.stopping;
        if let Some(prompt) = take(&mut self.unread, prompt_id) {
            let mail = Carried::by(&prompt);
            self.drop_queued(prompt, reason);
            self.no_longer_unread(prompt_id);
            self.mail_dropped(mail, by_agent).await;
            self.send_next().await;
        } else if let Some(prompt) = take(&mut self.deferred, prompt_id) {
            let mail = Carried::by(&prompt);
            self.drop_queued(prompt, reason);
            self.mail_dropped(mail, by_agent).await;
            if self.deferred.is_empty() {
                self.release_held().await;
            }
        }
    }

    /// The agent reads a prompt only with the next one sent.
    async fn on_deferred(&mut self, prompt_id: &str) {
        let Some(mut prompt) = take(&mut self.unread, prompt_id) else {
            return;
        };
        prompt.deferred = true;
        let mail = Carried::by(&prompt);
        self.deferred.push(prompt);
        self.publish("session.prompt_deferred", json!({"queueId": prompt_id}));
        self.no_longer_unread(prompt_id);
        self.mail_deferred(mail).await;
        self.send_next().await;
    }

    /// Shows the prompt held back for the deferred ones, when there is one.
    async fn release_held(&mut self) {
        if let Some(prompt) = self.held.take() {
            self.show_sent(&prompt, false).await;
        }
    }

    /// A session started without a first message has no title: the first prompt gives it one,
    /// as a first message would have, unless it was named meanwhile. `text` is only empty when the
    /// prompt is only pictures.
    async fn title_if_untitled(&mut self, text: &str) {
        let (id, now) = (self.id.clone(), self.sessions.clock.now());
        let title = if text.is_empty() {
            PICTURE_TITLE.to_string()
        } else {
            super::live::title_of(text)
        };
        let stored = self
            .sessions
            .with_db(move |conn| db::title_if_untitled(conn, &id, &title, now))
            .await;
        match stored {
            Ok(None) => {}
            Ok(Some(row)) => self.publish_updated(Ok(row)).await,
            Err(e) => self.publish_updated(Err(e)).await,
        }
    }

    /// A title the agent gave: stored when the rule takes it (`db::take_title`), with the time
    /// of now, and then sent as `session.updated`.
    async fn take_title(&mut self, title: String, by_user: bool) {
        let (id, now) = (self.id.clone(), self.sessions.clock.now());
        let stored = self
            .sessions
            .with_db(move |conn| {
                db::take_title(
                    conn,
                    &id,
                    Some(&title),
                    by_user,
                    db::TitleTime::NowIfTaken(now),
                )
            })
            .await;
        match stored {
            Ok((_, false)) => {}
            Ok((row, true)) => self.publish_updated(Ok(row)).await,
            Err(e) => self.publish_updated(Err(e)).await,
        }
    }

    /// Stores the time of the session and sends `session.updated`.
    async fn touch(&mut self) {
        let (id, now) = (self.id.clone(), self.sessions.clock.now());
        let stored = self
            .sessions
            .with_db(move |conn| db::touch(conn, &id, now))
            .await;
        self.publish_updated(stored).await;
    }

    /// Sends `session.updated` with the row a write left, or logs why the write failed.
    async fn publish_updated(&mut self, stored: Result<db::Row, SessionError>) {
        let view = match stored {
            Ok(row) => self.sessions.view(row).await,
            Err(e) => Err(e),
        };
        match view {
            Ok(mut view) => self.sessions.publish_updated(&mut view),
            Err(e) => self
                .sessions
                .log
                .error(&format!("Couldn't update session {}: {e}", self.id)),
        }
    }

    async fn on_command(&mut self, command: Command) {
        if self.ending {
            return match command {
                Command::End { grace, .. } => self.end(grace).await,
                Command::Items { reply } => {
                    let _ = reply.send(self.snapshot());
                }
                Command::EndIfEmpty { reply } => {
                    let _ = reply.send(false);
                }
                Command::SetLead { lead, reply } => {
                    let _ = reply.send(self.set_lead(lead).await);
                }
                // Dropping the reply answers `SessionEnded` (a listing: its driver is asked instead).
                _ => {}
            };
        }
        match command {
            Command::End { by_lead, grace } => {
                self.end_is_leads = by_lead;
                self.end(grace).await;
            }
            Command::StopForQuota { reason, grace } => {
                self.end(grace).await;
                self.ended_by = EndedBy::Agent;
                self.stopped_for_quota = Some(reason);
            }
            Command::EndIfEmpty { reply } => {
                let empty = self.is_empty();
                if empty {
                    if let Some(Entry::Running(handle)) =
                        self.sessions.live().entries.get_mut(&self.id)
                    {
                        handle.ending = true;
                    }
                    self.end(END_GRACE).await;
                }
                let _ = reply.send(empty);
            }
            Command::Prompt { message, reply } => {
                let is_hub_news = message.is_hub_news();
                let sent = self.prompt(message).await;
                if sent.is_ok() && !is_hub_news {
                    self.sessions.live().user_or_session_wrote(&self.id);
                }
                self.show_work();
                let _ = reply.send(sent);
            }
            Command::Run { cmd, reply } => {
                let queued = self.run_command(cmd).await;
                if queued.is_ok() {
                    self.sessions.live().user_or_session_wrote(&self.id);
                }
                self.show_work();
                let _ = reply.send(queued);
            }
            Command::Cancel { queue_id, reply } => {
                let cancelled = self.cancel_queued(&queue_id);
                self.show_work();
                let _ = reply.send(cancelled);
            }
            Command::Interrupt { by_lead, reply } => self.interrupt(by_lead, reply).await,
            Command::SendNow { reply } => self.send_now(reply).await,
            Command::StopTask { task_id, reply } => self.stop_task(task_id, reply).await,
            Command::Answer {
                request_id,
                answer,
                reply,
            } => {
                let _ = reply.send(self.answer(&request_id, answer).await);
            }
            Command::Reply {
                request_id,
                text,
                reply,
            } => {
                let sent = self.reply(&request_id, text).await;
                if sent.is_ok() {
                    self.sessions.live().user_or_session_wrote(&self.id);
                }
                self.show_work();
                let _ = reply.send(sent);
            }
            Command::SetModel { model, reply } => self.set_model(model, reply).await,
            Command::PickModel { id_or_name, reply } => self.pick_model(&id_or_name, reply).await,
            Command::SetMode { mode, reply } => self.set_mode(mode, reply).await,
            Command::SetEffort { effort, reply } => self.set_effort(effort, reply).await,
            Command::Rename { title, reply } => self.rename(title, reply).await,
            Command::ListExisting { reply } => self.list_existing(reply).await,
            Command::TakeOver { caller, reply } => {
                let _ = reply.send(self.take_over(&caller).await);
            }
            Command::SetLead { lead, reply } => {
                let _ = reply.send(self.set_lead(lead).await);
            }
            Command::LeadAnswers {
                request_id,
                given,
                reply,
            } => {
                let answered = self.lead_answers(&request_id, given).await;
                self.show_work();
                let _ = reply.send(answered);
            }
            Command::HandToUser {
                request_id,
                by,
                note,
                reply,
            } => {
                let _ = reply.send(self.hand_to_user(&request_id, by, note));
            }
            Command::Tool(command) => self.on_tool(command),
            Command::Items { reply } => {
                let _ = reply.send(self.snapshot());
            }
        }
    }

    async fn count_stop(&mut self, stopped: StoppedAs) {
        if self.is_worker && !self.ending {
            let now = Now {
                running: true,
                background: count_of(&self.background),
            };
            let is_read =
                std::mem::take(&mut self.stop_is_leads) && stopped == StoppedAs::Interrupted;
            self.sessions
                .worker_stopped(&self.id, stopped, now, is_read)
                .await;
        }
    }

    async fn count_end(&mut self, exit_reason: Option<&str>) {
        if !self.is_worker {
            return;
        }
        let stopped = match (self.stopped_for_quota, exit_reason) {
            (Some(_), _) => StoppedAs::Failed(FOR_QUOTA.to_string()),
            (None, Some(reason)) => StoppedAs::Failed(reason.to_string()),
            (None, None) => StoppedAs::Ended,
        };
        self.sessions
            .worker_stopped(&self.id, stopped, Now::default(), self.end_is_leads)
            .await;
    }

    async fn set_lead(&mut self, lead: Option<TeamMember>) -> Result<SessionView, SessionError> {
        let now = Now {
            running: true,
            background: count_of(&self.background),
        };
        let sessions = self.sessions.clone();
        let (before, row, ()) = {
            let held = sessions.marks.lock().await;
            sessions.write_lead(&held, &self.id, lead, now).await?
        };
        self.is_worker = row.lead.is_some();
        let lead_of = |row: &db::Row| row.lead.as_ref().map(|lead| lead.session.clone());
        if lead_of(&before) != lead_of(&row) {
            self.stop_is_leads = false;
            self.end_is_leads = false;
            if self.is_worker {
                self.joined();
            } else {
                self.left();
            }
        }
        self.sessions.view(row).await
    }

    async fn take_over(
        &mut self,
        caller: &Caller,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        let key = self.id.clone();
        let row = self
            .sessions
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        let mut view = self.sessions.view(row).await?;
        let launch = {
            let mut live = self.sessions.live();
            let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) else {
                return Err(SessionError::SessionEnded);
            };
            // Its end was asked for after this command was sent.
            if handle.ending {
                return Err(SessionError::SessionEnded);
            }
            if handle.owner.is(caller) {
                return Ok((view, None));
            }
            handle.owner = new_owner(caller);
            handle.owner.launch()
        };
        self.forget_allowed();
        self.sessions.publish_updated(&mut view);
        Ok((view, launch))
    }

    async fn set_model(
        &mut self,
        model: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    ) {
        if !self.models.iter().any(|m| m.id == model) {
            let _ = reply.send(Err(SessionError::UnknownModel));
            return;
        }
        let sent = self.live.set_model(&model).await;
        self.wait_switch(sent, model, "set_model", reply);
    }

    async fn pick_model(
        &mut self,
        id_or_name: &str,
        reply: oneshot::Sender<Result<String, SessionError>>,
    ) {
        let asked = id_or_name.to_lowercase();
        let by_id = self.models.iter().find(|m| m.id.to_lowercase() == asked);
        let by_name = || self.models.iter().find(|m| m.name.to_lowercase() == asked);
        match by_id.or_else(by_name) {
            Some(model) => self.set_model(model.id.clone(), reply).await,
            None => {
                let _ = reply.send(Err(SessionError::NoSuchModel {
                    asked: id_or_name.to_string(),
                    known: self.models.iter().map(|m| m.name.clone()).collect(),
                }));
            }
        }
    }

    async fn set_mode(
        &mut self,
        mode: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    ) {
        if !self.modes.iter().any(|m| m.id == mode) {
            let _ = reply.send(Err(SessionError::UnknownMode));
            return;
        }
        let sent = self.live.set_mode(&mode).await;
        self.wait_switch(sent, mode, "set_mode", reply);
    }

    async fn set_effort(
        &mut self,
        effort: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    ) {
        if !self.efforts.iter().any(|e| e.id == effort) {
            let _ = reply.send(Err(SessionError::UnknownEffort));
            return;
        }
        let sent = self.live.set_effort(&effort).await;
        self.wait_switch(sent, effort, "set_effort", reply);
    }

    /// Asks the agent to take a new name of the session; the answer comes once the agent
    /// replied (or did not within [`REPLY_TIMEOUT`]). A turn running goes on.
    async fn rename(
        &mut self,
        title: String,
        reply: oneshot::Sender<Result<LiveRename, SessionError>>,
    ) {
        match self.live.rename(&title).await {
            Ok(None) => {
                let _ = reply.send(Ok(LiveRename::NotSupported));
            }
            Ok(Some(answer)) => self.wait(answer, Then::Rename(reply)),
            Err(e) => {
                let _ = reply.send(live_rename_outcome(Some(Err(e))));
            }
        }
    }

    /// Waits for the agent's answer to a command, in the `select!`.
    fn wait(&mut self, answer: Reply, then: Then) {
        self.waits.push(Box::pin(async move {
            Over::Reply(then, answer_of(answer).await)
        }));
    }

    /// Asks the agent for the sessions in this session's folder; the answer comes once the agent
    /// replied (or did not within [`REPLY_TIMEOUT`]). A turn running goes on.
    async fn list_existing(&mut self, reply: ListSender) {
        match self.live.list_existing().await {
            Ok(None) => {
                let _ = reply.send(None);
            }
            Ok(Some(answer)) => self.waits.push(Box::pin(async move {
                Over::List(reply, answer_of(answer).await)
            })),
            Err(e) => {
                let _ = reply.send(self.listed(Some(Err(e))));
            }
        }
    }

    /// The list out of the agent's answer. Why there is none is only logged: the driver is asked
    /// next, so all the user could see is that it took longer.
    fn listed(
        &self,
        result: Option<Result<Vec<ExistingSession>, DriverError>>,
    ) -> Option<Vec<ExistingSession>> {
        let reason = match result {
            Some(Ok(sessions)) => return Some(sessions),
            Some(Err(DriverError::Exited)) => return None,
            Some(Err(e)) => super::driver_reason(&e),
            None => "no reply to the listing within 8s".to_string(),
        };
        self.sessions.log.error(&format!(
            "Couldn't list sessions through session {}: {reason}",
            self.id
        ));
        None
    }

    /// Waits for the agent's answer to a switch, in the `select!`; the `model_changed`,
    /// `mode_changed` or `effort_changed` the agent sends is forwarded as any event.
    fn wait_switch(
        &mut self,
        sent: Result<Reply, DriverError>,
        value: String,
        what: &'static str,
        reply: oneshot::Sender<Result<String, SessionError>>,
    ) {
        match sent {
            Ok(answer) => self.wait(answer, Then::Switch(value, what, reply)),
            Err(e) => {
                let _ = reply.send(Err(self.command_error(e)));
            }
        }
    }

    /// Ends the session by the user (K35: no exit reason): asks the CLI to end at once, and kills
    /// it once `grace` is over (sooner when asked again with a shorter one). The end itself comes
    /// with `exited`.
    async fn end(&mut self, grace: Duration) {
        let at = Instant::now() + grace;
        if self.ending {
            if let Some(kill_at) = self.kill_at {
                self.kill_at = Some(kill_at.min(at));
            }
            return;
        }
        self.ending = true;
        self.ended_by = EndedBy::User;
        self.live.close().await;
        self.kill_at = Some(at);
    }

    /// Whether the session was opened new and nothing was said in it. A resumed one never is,
    /// even with an empty history: an agent that cannot read its record gives that too.
    fn is_empty(&self) -> bool {
        self.history.is_none()
            && !self.turn_running
            && self.waiting().is_empty()
            && self.folder.items().is_empty()
    }

    /// Stops the turn (decision 17, K105, K128): nothing to stop answers at once; otherwise the
    /// agent is asked, the queued commands are dropped, and the answer comes once the agent
    /// replied (or did not within [`REPLY_TIMEOUT`]). The unread prompts stay until the adapter
    /// says what became of each. Never kills the CLI.
    async fn interrupt(&mut self, by_lead: bool, reply: oneshot::Sender<Result<(), SessionError>>) {
        self.sessions.live().user_stopped(&self.id);
        if !self.turn_running && self.unread.is_empty() && self.queue.is_empty() {
            let _ = reply.send(Ok(()));
            return;
        }
        let sent = self.live.interrupt().await;
        while let Some(queued) = self.queue.pop_front() {
            self.drop_queued(queued, None);
        }
        match sent {
            Ok(answer) => {
                self.stops += 1;
                self.stopping = true;
                self.stop_is_leads |= by_lead && self.turn_running;
                self.wait(answer, Then::Interrupt(reply));
            }
            Err(e) => {
                let _ = reply.send(Err(interrupt_error(e)));
            }
        }
    }

    /// Makes the agent read every unread prompt at once (PRD-49): asks it the way that disturbs
    /// it least, then forces it when that was refused or did not work within [`FORCE_AFTER`].
    /// Answers once none of the prompts unread now is unread any more, however that came: a
    /// Stop meanwhile is no error. Asked again while it goes on, both get its one result.
    async fn send_now(&mut self, reply: oneshot::Sender<Result<(), SessionError>>) {
        if let Some(sending) = &mut self.sending {
            sending.replies.push(reply);
            return;
        }
        let refused = if self.unread.is_empty() {
            Some(Ok(()))
        } else if !self.live.can_send_now() {
            Some(Err(SessionError::SendNowUnsupported))
        } else if self.compacting {
            Some(Err(SessionError::Compacting))
        } else {
            None
        };
        if let Some(answer) = refused {
            let _ = reply.send(answer);
            return;
        }
        let now = Instant::now();
        self.sendings += 1;
        self.sending = Some(Sending {
            number: self.sendings,
            batch: self.unread.iter().map(|p| p.queue_id.clone()).collect(),
            replies: vec![reply],
            force_at: Some(now + FORCE_AFTER),
            give_up_at: now + SEND_NOW_TIMEOUT,
        });
        self.publish("session.send_now", json!({"sending": true}));
        self.ask_send_now(false).await;
    }

    async fn ask_send_now(&mut self, force: bool) {
        match self.live.send_now(force).await {
            Ok(answer) => {
                let number = self.sendings;
                self.wait(answer, Then::SendNow { number, force });
            }
            Err(e) => self.send_now_failed(force, e),
        }
    }

    /// The agent refused to read at once: the way that disturbs least is followed by the forced
    /// one now, not after [`FORCE_AFTER`]; the forced one was the last.
    fn send_now_failed(&mut self, force: bool, err: DriverError) {
        // The end of the CLI answers it.
        if matches!(err, DriverError::Exited) {
            return;
        }
        if force {
            self.end_send_now(Err(interrupt_error(err)));
        } else if let Some(sending) = &mut self.sending
            && let Some(force_at) = &mut sending.force_at
        {
            *force_at = Instant::now();
        }
    }

    /// When a `send_now` going on needs something done next.
    fn send_now_due(&self) -> Option<Instant> {
        let sending = self.sending.as_ref()?;
        // While a Stop is on its way it takes the prompts back; forcing would start the agent
        // again.
        let force_at = sending.force_at.filter(|_| self.stops == 0);
        Some(force_at.map_or(sending.give_up_at, |at| at.min(sending.give_up_at)))
    }

    async fn on_send_now_due(&mut self) {
        let Some(sending) = &mut self.sending else {
            return;
        };
        let now = Instant::now();
        if now >= sending.give_up_at {
            let name = self.agent_name().await;
            self.end_send_now(Err(SessionError::AgentError(format!(
                "{name} didn't read it within 10 seconds"
            ))));
            return;
        }
        let due = sending.force_at.take_if(|at| *at <= now).is_some();
        // Forcing would stop the compaction. The prompts may still be read after it, in time.
        if due && !self.compacting && !self.ending {
            self.ask_send_now(true).await;
        }
    }

    /// A prompt was read, dropped or deferred: a `send_now` with none left is done.
    fn no_longer_unread(&mut self, prompt_id: &str) {
        let Some(sending) = &mut self.sending else {
            return;
        };
        sending.batch.retain(|id| id != prompt_id);
        if sending.batch.is_empty() {
            self.end_send_now(Ok(()));
        }
    }

    fn end_send_now(&mut self, result: Result<(), SessionError>) {
        if let Some(sending) = self.sending.take() {
            self.publish("session.send_now", json!({"sending": false}));
            for reply in sending.replies {
                let _ = reply.send(result.clone());
            }
        }
    }

    /// The name the user gave the agent, as it is now.
    async fn agent_name(&mut self) -> String {
        let id = self.id.clone();
        match self.sessions.with_db(move |conn| db::find(conn, &id)).await {
            Ok(Some(row)) => row.agent_name,
            _ => "The agent".to_string(),
        }
    }

    /// Stops one piece of background work (PRD-20 I3): work no longer listed answers `Ok` at
    /// once and is not passed on; work that cannot be stopped is `TaskNotStoppable`; otherwise
    /// the agent is asked, and the answer comes once it replied (or did not within
    /// [`REPLY_TIMEOUT`]). Leaves the turn and the queue alone.
    async fn stop_task(
        &mut self,
        task_id: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    ) {
        let Some(item) = self.background.iter().find(|item| item.id == task_id) else {
            let _ = reply.send(Ok(()));
            return;
        };
        if !item.stoppable {
            let _ = reply.send(Err(SessionError::TaskNotStoppable));
            return;
        }
        match self.live.stop_task(&task_id).await {
            Ok(answer) => self.wait(answer, Then::StopTask(reply)),
            Err(e) => {
                let _ = reply.send(Err(interrupt_error(e)));
            }
        }
    }

    /// Where the request `request_id` is in `open`: it must be of this generation, open and not
    /// answered (K105).
    fn open_request(&self, request_id: &str) -> Result<usize, SessionError> {
        let (generation, agent_id) =
            parse_request_id(request_id).ok_or(SessionError::RequestNotFound)?;
        if generation != self.generation {
            return Err(SessionError::AlreadyAnswered);
        }
        let Some(index) = self
            .open
            .iter()
            .position(|open| open.request.request_id == agent_id)
        else {
            return Err(if self.closed.contains(agent_id) {
                SessionError::AlreadyAnswered
            } else {
                SessionError::RequestNotFound
            });
        };
        if let Asker::Agent { answered: true } = self.open[index].asker {
            return Err(SessionError::AlreadyAnswered);
        }
        Ok(index)
    }

    /// Answers a request (K21): the answer is checked against the request the agent sent before
    /// the agent gets it.
    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), SessionError> {
        let index = self.open_request(request_id)?;
        let open = &mut self.open[index];
        open.request
            .check(&answer)
            .map_err(|_| SessionError::BadAnswer)?;
        if let (Asker::Hub(_), Answer::Option { option_id }) = (&open.asker, &answer) {
            let mut options = open.request.options.iter();
            let picked = options.find(|option| option.id == *option_id);
            let label = picked.map(|option| option.label.clone());
            self.answer_question(index, Answered::of(option_id), &label.unwrap_or_default());
            return Ok(());
        }
        match self.live.answer(&open.request.request_id, answer).await {
            Ok(()) => {
                open.asker = Asker::Agent { answered: true };
                Ok(())
            }
            Err(e) => Err(self.command_error(e)),
        }
    }

    /// Answers a request with a message. The message goes first: an agent told no before it has
    /// the message goes on without reading it.
    async fn reply(&mut self, request_id: &str, text: String) -> Result<(), SessionError> {
        let index = self.open_request(request_id)?;
        let message = Message {
            text: text.clone(),
            pictures: Vec::new(),
            sender: Sender::User,
            given: Prompt::from(text.as_str()),
            of_team: None,
        };
        self.prompt(message).await?;
        // No event is taken in between, so the request is still at `index`.
        let open = &mut self.open[index];
        if let Asker::Hub(_) = open.asker {
            self.answer_question(index, Answered::Denied, REPLIED);
            return Ok(());
        }
        match self
            .live
            .refuse(&open.request.request_id, &text, WordsFrom::User)
            .await
        {
            Ok(()) => {
                open.asker = Asker::Agent { answered: true };
                Ok(())
            }
            Err(e) => Err(self.command_error(e)),
        }
    }

    /// The wait for a reply is over: answers its command.
    fn on_reply(&mut self, then: Then, result: Option<Result<(), DriverError>>) {
        match then {
            Then::SendNow { number, force } => {
                // Accepted is not read: only a refusal says something, and only of the one that
                // still goes on.
                if let Some(Err(e)) = result
                    && self.sending.as_ref().is_some_and(|s| s.number == number)
                {
                    self.send_now_failed(force, e);
                }
            }
            Then::Interrupt(reply) => {
                self.stops -= 1;
                if matches!(result, Some(Ok(())))
                    && let Some(sending) = &mut self.sending
                {
                    // The agent gives the prompts up: the events that say so come next.
                    sending.force_at = None;
                }
                let result = match result {
                    None => Err(SessionError::AgentError(
                        "no reply to interrupt within 8s".to_string(),
                    )),
                    Some(Ok(())) => Ok(()),
                    Some(Err(e)) => {
                        self.stopping = false;
                        self.stop_is_leads = false;
                        Err(interrupt_error(e))
                    }
                };
                let _ = reply.send(result);
            }
            Then::StopTask(reply) => {
                let result = match result {
                    None => Err(SessionError::AgentError(
                        "no reply to stop within 8s".to_string(),
                    )),
                    Some(Ok(())) => Ok(()),
                    Some(Err(e)) => Err(interrupt_error(e)),
                };
                let _ = reply.send(result);
            }
            Then::Switch(value, what, reply) => {
                let result = match result {
                    None => Err(SessionError::AgentRejected(format!(
                        "no reply to {what} within 8s"
                    ))),
                    Some(Ok(())) => Ok(value),
                    Some(Err(e)) => Err(self.command_error(e)),
                };
                let _ = reply.send(result);
            }
            Then::Rename(reply) => {
                let _ = reply.send(live_rename_outcome(result));
            }
        }
    }

    /// Cancels a request (by its id without the prefix), as if the agent said so.
    fn cancel(&mut self, request_id: &str) {
        self.close(request_id, RequestOutcome::Cancelled, None);
    }

    /// Says that a request taken out of `open` is closed.
    fn close(&mut self, request_id: &str, outcome: RequestOutcome, label: Option<String>) {
        let event = SessionEvent::RequestClosed {
            request_id: request_id.to_string(),
            outcome,
            label,
            by: None,
        };
        self.closed.insert(request_id.to_string());
        self.folder.push_event(&event);
        self.forward(&event);
        if let SessionEvent::RequestClosed { label, .. } = &event {
            self.ask_closed(request_id, outcome, label.as_deref(), None);
        }
    }

    /// Hands a prompt to the agent: as a new turn, or while a turn runs or another prompt is
    /// unread, with `add_prompt`, so the agent reads them in the order they were sent.
    async fn prompt(&mut self, message: Message) -> Result<String, SessionError> {
        let said = message.said_by_user().filter(|_| self.is_worker);
        let queue_id = self.hand_over(message).await?;
        if let Some(said) = said {
            self.sessions.user_said(&self.id, said).await;
        }
        Ok(queue_id)
    }

    async fn hand_over(&mut self, message: Message) -> Result<String, SessionError> {
        let kept = if message.is_command_of_user() || message.is_hub_news() {
            Vec::new()
        } else {
            self.sessions.take_kept_mail(&self.id).await
        };
        let (note_ids, notes): (Vec<_>, Vec<_>) = kept.into_iter().unzip();
        let Message {
            text,
            pictures,
            sender,
            given: mut prompt,
            of_team,
        } = message;
        let mail = match sender {
            Sender::User | Sender::Hub => None,
            Sender::Session(mail) => Some(*mail),
        };
        prompt.text = with_notes(&notes, &prompt.text);
        let taken = note_ids.clone();
        self.prompts += 1;
        let queue_id = format!("p{}", self.prompts);
        let queued = Queued {
            queue_id: queue_id.clone(),
            text,
            pictures,
            mail,
            command: None,
            deferred: false,
            notes,
            note_ids,
            of_team,
        };
        let given = self.give(queued, &prompt).await;
        if given.is_err() {
            self.keep_notes(&taken, KeptWhy::Later, false);
        }
        given.map(|()| queue_id)
    }

    async fn give(&mut self, queued: Queued, prompt: &Prompt) -> Result<(), SessionError> {
        self.publish("session.prompt_queued", shown(&queued));
        if gives_title(&queued) {
            self.title_if_untitled(&queued.text).await;
        }
        if !self.turn_running && self.unread.is_empty() {
            return self.send(queued, prompt).await;
        }
        match self.live.add_prompt(&queued.queue_id, prompt).await {
            Ok(()) => {
                self.mail_waits(&queued);
                self.unread.push(queued);
                Ok(())
            }
            // The end of the CLI drops it.
            Err(DriverError::Exited) if queued.mail.is_none() => {
                self.unread.push(queued);
                Ok(())
            }
            Err(e) => {
                self.drop_queued(queued, None);
                Err(self.command_error(e))
            }
        }
    }

    /// Queues a Hub command (PRD-21), numbered with the prompts, or sends it at once when no
    /// turn runs and no prompt is unread. An `exclusive` one already queued or handed to the
    /// agent in this turn is refused, with nothing queued or sent out. Never titles the session.
    async fn run_command(&mut self, cmd: HubCommand) -> Result<String, SessionError> {
        let spec = spec_of(&cmd);
        if spec.exclusive {
            let queued = self.queue.iter().any(|queued| {
                queued
                    .command
                    .as_ref()
                    .is_some_and(|other| other.name() == cmd.name())
            });
            if queued || self.in_flight.contains(cmd.name()) {
                return Err(SessionError::CommandPending(spec.noun));
            }
        }
        self.prompts += 1;
        let queue_id = format!("p{}", self.prompts);
        let text = text_of(&cmd);
        self.publish(
            "session.prompt_queued",
            json!({"queueId": queue_id, "text": text, "command": {"name": cmd.name()}}),
        );
        let queued = Queued {
            queue_id: queue_id.clone(),
            text,
            pictures: Vec::new(),
            mail: None,
            command: Some(cmd),
            deferred: false,
            notes: Vec::new(),
            note_ids: Vec::new(),
            of_team: None,
        };
        if self.turn_running || !self.unread.is_empty() || !self.queue.is_empty() {
            self.queue.push_back(queued);
            return Ok(queue_id);
        }
        self.send(queued, &Prompt::default())
            .await
            .map(|()| queue_id)
    }

    /// Takes a queued command off the queue (`session.prompt_dropped`, no item), when its spec
    /// says it can be cancelled; a prompt the agent has not read cannot be.
    fn cancel_queued(&mut self, queue_id: &str) -> Result<(), SessionError> {
        let Some(index) = self
            .queue
            .iter()
            .position(|queued| queued.queue_id == queue_id)
        else {
            let waits = self
                .waiting()
                .iter()
                .any(|queued| queued.queue_id == queue_id);
            return Err(if waits {
                SessionError::NotCancellable
            } else {
                SessionError::NotQueued
            });
        };
        let cancellable = self.queue[index]
            .command
            .as_ref()
            .is_some_and(|cmd| spec_of(cmd).cancellable);
        if !cancellable {
            return Err(SessionError::NotCancellable);
        }
        self.queue.remove(index);
        self.publish("session.prompt_dropped", json!({"queueId": queue_id}));
        Ok(())
    }

    /// Sends the next queued command once no turn runs and no prompt is unread.
    async fn send_next(&mut self) {
        while !self.turn_running && self.unread.is_empty() && !self.ending {
            let Some(queued) = self.queue.pop_front() else {
                return;
            };
            if self.send(queued, &Prompt::default()).await.is_ok() {
                return;
            }
        }
    }

    /// Starts a turn with a prompt, as it was typed, or with a Hub command (`run_command`); either
    /// shows as the user's message once sent, a prompt only after the deferred ones. When the CLI
    /// has ended it is kept (the end drops it); when the agent refuses it, it is dropped now. A
    /// mail is dropped now either way: its sender is told whether the agent got it.
    /// `prompt` is what the agent gets of a prompt; a command has none.
    async fn send(&mut self, queued: Queued, prompt: &Prompt) -> Result<(), SessionError> {
        let sent = match &queued.command {
            Some(cmd) => self.live.run_command(cmd).await,
            None => self.live.prompt(prompt).await,
        };
        match sent {
            Ok(()) => {
                // A command does not make the agent read the deferred prompts.
                if queued.command.is_none() && !self.deferred.is_empty() {
                    self.mail_waits(&queued);
                    self.held = Some(queued);
                    self.set_turn_running(true);
                    return Ok(());
                }
                self.show_sent(&queued, false).await;
                self.set_turn_running(true);
                if let Some(cmd) = &queued.command
                    && spec_of(cmd).exclusive
                {
                    self.in_flight.insert(cmd.name());
                }
                Ok(())
            }
            Err(DriverError::Exited) if queued.mail.is_none() => {
                if queued.command.is_some() {
                    self.queue.push_front(queued);
                } else {
                    self.unread.push(queued);
                }
                Ok(())
            }
            Err(e) => {
                self.drop_queued(queued, None);
                Err(self.command_error(e))
            }
        }
    }

    /// Shows a prompt or command that reached the agent as the user's message. A mail is not one
    /// the user sent, so it leaves the time of the last one alone.
    async fn show_sent(&mut self, queued: &Queued, mid_turn: bool) {
        let mut data = shown(queued);
        if mid_turn {
            data["midTurn"] = json!(true);
        }
        self.publish("session.user_message", data);
        if queued.mail.is_none() {
            self.sessions.sent(&self.id).await;
        }
        self.mail_read(queued).await;
        self.folder.push_prompt(
            &queued.text,
            queued.pictures.clone(),
            queued.mail.clone(),
            queued.notes.clone(),
            true,
            mid_turn,
        );
    }

    /// Drops a prompt or command the agent will not get: `session.prompt_dropped`, and for a
    /// prompt a `Not sent` item. A dropped command just goes (PRD-21 decision 17).
    fn drop_queued(&mut self, queued: Queued, reason: Option<&str>) {
        let mut data = json!({"queueId": queued.queue_id});
        if let Some(reason) = reason {
            data["reason"] = json!(reason);
        }
        self.publish("session.prompt_dropped", data);
        if queued.command.is_none() {
            self.folder.push_prompt(
                &queued.text,
                queued.pictures,
                queued.mail,
                queued.notes,
                false,
                false,
            );
        }
    }

    /// Everything sent in the Hub that does not show as the user's message yet, in the order it
    /// was sent.
    fn waiting(&self) -> Vec<&Queued> {
        let mut waiting: Vec<&Queued> = self
            .unread
            .iter()
            .chain(&self.deferred)
            .chain(&self.held)
            .chain(&self.queue)
            .collect();
        waiting.sort_by_key(|queued| number_of(&queued.queue_id));
        waiting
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
        let mut items = self.history.clone().unwrap_or_default();
        items.extend(self.folder.items());
        let pending = self
            .open
            .iter()
            .map(|open| self.shown(&open.request))
            .collect();
        Snapshot {
            items,
            pending,
            queued: self.waiting().into_iter().cloned().collect(),
            turn_running: self.turn_running,
            seq: self.sessions.seq(),
            model: self.model.clone(),
            mode: self.mode.clone(),
            models: self.models.clone(),
            modes: self.modes.clone(),
            efforts: self.efforts.clone(),
            effort: self.effort.clone(),
            usage: self.usage,
            sending_now: self.sending.is_some(),
            can_send_now: self.live.can_send_now(),
        }
    }

    /// The end of the CLI, whatever ended it (K22): the unread prompts and the queued commands
    /// are dropped (a command with `session.prompt_dropped` only; a deferred prompt is not: the
    /// agent still reads it once resumed), the requests still open are cancelled, then the session is ended and `session.updated` says so. The launch ticket is
    /// dropped before anything else.
    async fn finish(mut self, reason: Option<String>) {
        // The agent ended: its key goes first, so whoever sees the end (`session.updated`, the
        // `_ended` sender dropped) finds it revoked.
        drop(self.launch.take());
        // The CLI ended during a turn: that turn is over too (I5).
        if self.turn_running {
            self.sessions.quotas().turn_ended(&self.agent_id);
        }
        // Before the prompts are dropped: they were not read, so whoever waits gets
        // `SessionEnded`, by the dropped senders.
        if self.sending.take().is_some() {
            self.publish("session.send_now", json!({"sending": false}));
        }
        self.release_held().await;
        self.mail_turn_over(MailEnd::Failed);
        let mut left = std::mem::take(&mut self.unread);
        left.extend(std::mem::take(&mut self.queue));
        left.sort_by_key(|queued| number_of(&queued.queue_id));
        let why = self.sessions.why_ended(&self.agent_id);
        for queued in left {
            let mail = Carried::by(&queued);
            self.drop_queued(queued, None);
            self.keep_carried(mail, why).await;
        }
        self.keep_all_to_give_again(why).await;
        self.sessions.close_mail_left_with_agent(&self.id, why);
        for open in std::mem::take(&mut self.open) {
            self.cancel(&open.request.request_id);
        }
        self.set_asks(Vec::new());
        // Whatever still waits gets `SessionEnded` (a listing: its driver is asked instead): these
        // by their dropped senders, the commands not taken yet with the receiver.
        self.waits.clear();
        self.commands.close();
        let exit_reason = match self.ended_by {
            EndedBy::Agent => self.stopped_for_quota.map(str::to_string).or(reason),
            EndedBy::User => None,
        };
        // The CLI ended by itself with a reason after it had started: a failure to see.
        if self.ready && self.ended_by == EndedBy::Agent && exit_reason.is_some() {
            self.sessions.attention_failed(&self.id).await;
        }
        self.count_end(exit_reason.as_deref()).await;
        let key = self.id.clone();
        let row = self
            .sessions
            .with_db(move |conn| db::find(conn, &key))
            .await;
        let view = match row {
            Ok(Some(row)) => match self.sessions.facts_of(&row).await {
                Ok(facts) => Some(row.view(
                    SessionState::Ended,
                    false,
                    Vec::new(),
                    exit_reason.clone(),
                    None,
                    &facts,
                )),
                Err(e) => {
                    self.sessions
                        .log
                        .error(&format!("Couldn't describe ended session {}: {e}", self.id));
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                self.sessions
                    .log
                    .error(&format!("Couldn't read ended session {}: {e}", self.id));
                None
            }
        };
        let mut live = self.sessions.live();
        live.entries.remove(&self.id);
        live.publish_waiting();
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

/// What a running session did with a new name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LiveRename {
    Done,
    /// The agent has no way to take a name while it runs.
    NotSupported,
    /// Holds the reason.
    Failed(String),
}

/// The outcome of a rename sent to the agent: `None` when it did not answer in time, else its
/// answer. An agent whose CLI ended (`Exited`, also a reply whose sender was dropped) is
/// `SessionEnded`: the name is then written while the session does not run.
pub(super) fn live_rename_outcome(
    result: Option<Result<(), DriverError>>,
) -> Result<LiveRename, SessionError> {
    match result {
        None => Ok(LiveRename::Failed(
            "no reply to rename within 8s".to_string(),
        )),
        Some(Ok(())) => Ok(LiveRename::Done),
        Some(Err(DriverError::Exited)) => Err(SessionError::SessionEnded),
        Some(Err(e)) => Ok(LiveRename::Failed(e.to_string())),
    }
}

/// The error of an interrupt or a stop the agent did not take (K128): `SessionEnded` once its
/// CLI ended, else `AgentError` with the agent's reason.
fn interrupt_error(err: DriverError) -> SessionError {
    match err {
        DriverError::Exited => SessionError::SessionEnded,
        DriverError::Rejected(reason) | DriverError::Protocol(reason) => {
            SessionError::AgentError(reason)
        }
        other => SessionError::AgentError(super::driver_reason(&other)),
    }
}

/// The data of a message about a prompt or command: `pictures` and `mail` only when it has any.
fn shown(queued: &Queued) -> Value {
    let mut data = json!({"queueId": queued.queue_id, "text": queued.text});
    if !queued.pictures.is_empty() {
        data["pictures"] = json!(queued.pictures);
    }
    if let Some(mail) = &queued.mail {
        data["mail"] = json!(mail);
    }
    if !queued.notes.is_empty() {
        data["notes"] = json!(queued.notes);
    }
    data
}

fn gives_title(queued: &Queued) -> bool {
    let is_hub_news = queued.mail.as_ref().is_some_and(|mail| mail.hub.is_some());
    let is_empty = queued.text.trim().is_empty() && queued.pictures.is_empty();
    !is_hub_news && !is_empty
}

/// The prompt `queue_id`, taken out of `prompts`.
fn take(prompts: &mut Vec<Queued>, queue_id: &str) -> Option<Queued> {
    let at = prompts
        .iter()
        .position(|prompt| prompt.queue_id == queue_id)?;
    Some(prompts.remove(at))
}

/// The `n` of a queue id `p<n>`.
fn number_of(queue_id: &str) -> u64 {
    queue_id.trim_start_matches('p').parse().unwrap_or(u64::MAX)
}

/// `g<n>-<the agent's id>` split into its generation and the agent's id; `None` when it is
/// not of that shape.
fn parse_request_id(id: &str) -> Option<(u32, &str)> {
    let (generation, agent_id) = id.strip_prefix('g')?.split_once('-')?;
    if generation.is_empty() || !generation.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if agent_id.is_empty() {
        return None;
    }
    Some((generation.parse().ok()?, agent_id))
}
