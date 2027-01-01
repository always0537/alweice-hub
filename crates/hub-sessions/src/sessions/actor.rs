use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use futures_util::FutureExt;
use hub_agent_base::session::command::{spec_of, text_of};
use hub_agent_base::session::{
    Answer, BackgroundItem, Choice, ContextParts, DriverError, ExistingSession, Folder, HubCommand,
    HubEvent, HubNews, Item, LiveSession, Mail, MailKind, PICTURE_TITLE, Prompt, REPLIED, Reply,
    Request, RequestOutcome, SessionEvent, TurnEnd, WordsFrom, with_notes,
};
use hub_live::caller::new_owner;
use serde_json::{Value, json};
use tokio::sync::oneshot::error::TryRecvError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::live::{Counters, END_GRACE, EndedBy, EndedInfo, Entry, Live, QuotaStop};
use super::notices::Why;
use super::reports::{FOR_QUOTA, StoppedAs, count_of};
use super::returns::{ReturnNote, ReturnNoteKind, Settings};
use super::team_mail::{KeptWhy, MailEnd};
use super::teams::{Now, TeamMember};
use super::{
    Caller, Launch, NoticeKind, Queued, SessionError, SessionState, SessionView, Sessions, Usage,
    db,
};
use crate::agent_mcp::LaunchTicket;

pub(super) mod asks;
mod auto_compact;
pub(super) mod lead_answers;
pub(super) mod questions;
pub(super) mod team_mail;

use asks::{Ask, HandedBy};
use auto_compact::COMPACT;
use lead_answers::{LeadAnswer, LeadSaid};
use questions::{Answered, Question, ToolCommand, Unused};
use team_mail::{Carried, Letter, OfTeam};

pub(super) enum Command {
    Prompt {
        message: Message,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    Run {
        cmd: HubCommand,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    Cancel {
        queue_id: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    Interrupt {
        by_lead: bool,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    SendNow {
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    StopTask {
        task_id: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    Answer {
        request_id: String,
        answer: Answer,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    Reply {
        request_id: String,
        text: String,
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    SetModel {
        model: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    PickModel {
        id_or_name: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    SetMode {
        mode: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    SetEffort {
        effort: String,
        reply: oneshot::Sender<Result<String, SessionError>>,
    },
    End {
        by_lead: bool,
        grace: Duration,
    },
    StopForQuota {
        stop: QuotaStop,
        grace: Duration,
    },
    EndIfEmpty {
        reply: oneshot::Sender<bool>,
    },
    Rename {
        title: String,
        reply: oneshot::Sender<Result<LiveRename, SessionError>>,
    },
    ListExisting {
        reply: ListSender,
    },
    Context {
        reply: ContextSender,
    },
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
    Tool(ToolCommand),
    GoOn,
    ExtraAllowed,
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
            Sender::User => Some(said_by_user(&self.text)),
            Sender::Hub | Sender::Session(_) => None,
        }
    }
}

type ListSender = oneshot::Sender<Option<Vec<ExistingSession>>>;
type ContextSender = oneshot::Sender<Result<Option<ContextParts>, SessionError>>;

const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

/// An agent whose step moved to the background reads the prompts within a second: after this the
/// step is one that cannot be moved.
const FORCE_AFTER: Duration = Duration::from_secs(2);

const SEND_NOW_TIMEOUT: Duration = Duration::from_secs(10);

type Wait = Pin<Box<dyn Future<Output = Over> + Send>>;

enum Over {
    Reply(Then, Option<Result<(), DriverError>>),
    List(
        ListSender,
        Option<Result<Vec<ExistingSession>, DriverError>>,
    ),
    Context(ContextSender, Option<Result<ContextParts, DriverError>>),
}

async fn answer_of<T>(
    answer: oneshot::Receiver<Result<T, DriverError>>,
) -> Option<Result<T, DriverError>> {
    tokio::time::timeout(REPLY_TIMEOUT, answer)
        .await
        .ok()
        .map(|answer| answer.unwrap_or(Err(DriverError::Exited)))
}

enum Then {
    Interrupt(oneshot::Sender<Result<(), SessionError>>),
    SendNow {
        number: u64,
        force: bool,
    },
    StopTask(oneshot::Sender<Result<(), SessionError>>),
    Switch(
        String,
        &'static str,
        oneshot::Sender<Result<String, SessionError>>,
    ),
    Rename(oneshot::Sender<Result<LiveRename, SessionError>>),
}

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

struct Sending {
    number: u64,
    batch: Vec<String>,
    replies: Vec<oneshot::Sender<Result<(), SessionError>>>,
    force_at: Option<Instant>,
    give_up_at: Instant,
}

struct Open {
    request: Request,
    asker: Asker,
    lead_said: Option<LeadSaid>,
}

enum Asker {
    Agent { answered: bool },
    Hub(Question),
}

struct Exited(Option<String>);

enum Setting {
    Mode,
    Model,
    Effort,
}

struct News {
    news: HubNews,
    after: u64,
}

pub(super) struct Actor {
    sessions: Sessions,
    id: String,
    agent_id: String,
    live: Box<dyn LiveSession>,
    was_told: bool,
    started_at: Instant,
    commands: mpsc::UnboundedReceiver<Command>,
    _ended: watch::Sender<()>,
    generation: u32,
    prompts: u64,
    history: Option<Vec<Item>>,
    folder: Folder,
    open: Vec<Open>,
    asks: Vec<Ask>,
    questions: u64,
    unused: Vec<Unused>,
    closed: HashSet<String>,
    unread: Vec<Queued>,
    /// The prompts the agent could not take back: it reads them with the next `prompt`.
    deferred: Vec<Queued>,
    /// The prompt sent while some were `deferred`: the agent reads those first.
    held: Option<Queued>,
    queue: VecDeque<Queued>,
    to_give: VecDeque<Queued>,
    news: Option<News>,
    waits_for_quota: bool,
    handing: Option<Queued>,
    turn_running: bool,
    compacting: bool,
    hub_compacts: bool,
    checks_when_settled: bool,
    sending: Option<Sending>,
    sendings: u64,
    stops: usize,
    in_flight: HashSet<&'static str>,
    background: Vec<BackgroundItem>,
    models: Vec<Choice>,
    modes: Vec<Choice>,
    model: Option<String>,
    mode: Option<String>,
    efforts: Vec<Choice>,
    effort: Option<String>,
    usage: Option<Usage>,
    state: SessionState,
    ended_by: EndedBy,
    stopped_for_quota: Option<QuotaStop>,
    user_spoke: bool,
    is_worker: bool,
    stopping: bool,
    stop_is_leads: bool,
    end_is_leads: bool,
    reading: Vec<String>,
    left_with_agent: Vec<String>,
    to_give_again: Vec<Letter>,
    waits: Vec<Wait>,
    ending: bool,
    kill_at: Option<Instant>,
    stopped_at: Option<Instant>,
    ready: bool,
    coming_back: bool,
    later: Vec<Command>,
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
        is_new: bool,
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
            was_told: !is_new,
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
            to_give: VecDeque::new(),
            news: None,
            waits_for_quota: false,
            handing: None,
            turn_running: false,
            compacting: false,
            hub_compacts: false,
            checks_when_settled: false,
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
            user_spoke: false,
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
            coming_back: false,
            later: Vec::new(),
            launch,
        }
    }

    pub(super) async fn run(mut self) {
        self.left_with_agent = self.sessions.mail_with_agent(&self.id);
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
        if self.sessions.live().is_returning(&self.id)
            && let Err(Exited(reason)) = self.come_back().await
        {
            return self.finish(reason).await;
        }
        loop {
            if let Err(Exited(reason)) = self.step().await {
                return self.finish(reason).await;
            }
        }
    }

    async fn take_event(&mut self, event: Option<SessionEvent>) -> Result<(), Exited> {
        match event {
            None => return Err(Exited(None)),
            Some(SessionEvent::Exited { reason }) => return Err(Exited(reason)),
            Some(event) => self.on_event(event).await,
        }
        Ok(())
    }

    async fn step(&mut self) -> Result<(), Exited> {
        self.show_work();
        let send_now_due = self.send_now_due();
        tokio::select! {
            event = self.live.next_event() => self.take_event(event).await?,
            Some(command) = self.commands.recv() => {
                if self.coming_back
                    && !matches!(command, Command::End { .. } | Command::StopForQuota { .. })
                {
                    self.later.push(command);
                } else {
                    self.on_command(command).await;
                }
            }
            over = wait_any(&mut self.waits), if !self.waits.is_empty() => match over {
                Over::Reply(then, result) => self.on_reply(then, result),
                Over::List(reply, result) => {
                    let _ = reply.send(self.listed(result));
                }
                Over::Context(reply, result) => {
                    let _ = reply.send(context_told(result));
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
        Ok(())
    }

    async fn come_back(&mut self) -> Result<(), Exited> {
        let wanted = {
            let live = self.sessions.live();
            let returning = live.returning.get(&self.id);
            returning.map_or_else(Settings::default, |one| one.settings.clone())
        };
        self.coming_back = true;
        let notes = self.set_back(wanted).await?;
        self.coming_back = false;
        if !self.ending {
            self.go_on_from_there(notes).await;
        }
        for command in std::mem::take(&mut self.later) {
            self.on_command(command).await;
        }
        Ok(())
    }

    async fn set_back(&mut self, wanted: Settings) -> Result<Vec<ReturnNote>, Exited> {
        let mut notes = Vec::new();
        for (setting, id) in [
            (Setting::Mode, wanted.mode),
            (Setting::Model, wanted.model),
            (Setting::Effort, wanted.effort),
        ] {
            let (kind, now, choices) = match setting {
                Setting::Mode => (ReturnNoteKind::Mode, &self.mode, &self.modes),
                Setting::Model => (ReturnNoteKind::Model, &self.model, &self.models),
                Setting::Effort => (ReturnNoteKind::Effort, &self.effort, &self.efforts),
            };
            let Some(id) = id.filter(|id| now.as_ref() != Some(id)) else {
                continue;
            };
            let choice = choices.iter().find(|choice| choice.id == id);
            let name = choice.map_or_else(|| id.clone(), |choice| choice.name.clone());
            let (reply, answer) = oneshot::channel();
            match setting {
                Setting::Mode => self.set_mode(id, reply).await,
                Setting::Model => self.set_model(id, reply).await,
                Setting::Effort => self.set_effort(id, reply).await,
            }
            if let Err(e) = self.answer_to(answer).await? {
                let why = ReturnNote::why(&e);
                notes.push(ReturnNote { kind, name, why });
            }
            self.take_ready_events().await?;
            if self.ending {
                break;
            }
        }
        Ok(notes)
    }

    async fn answer_to<T>(&mut self, mut answer: oneshot::Receiver<T>) -> Result<T, Exited> {
        loop {
            match answer.try_recv() {
                Ok(answer) => return Ok(answer),
                Err(TryRecvError::Closed) => return Err(Exited(None)),
                Err(TryRecvError::Empty) => self.step().await?,
            }
        }
    }

    async fn take_ready_events(&mut self) -> Result<(), Exited> {
        while let Some(event) = self.live.next_event().now_or_never() {
            self.take_event(event).await?;
        }
        Ok(())
    }

    async fn go_on_from_there(&mut self, notes: Vec<ReturnNote>) {
        let sessions = self.sessions.clone();
        {
            let mut live = sessions.live();
            if live.shutting_down {
                return;
            }
            let Some(returning) = live.returning.remove(&self.id) else {
                return;
            };
            if let Some(counters) = live.counters.get(&self.id) {
                self.prompts = counters.prompts;
            }
            let has_its_mode = notes.iter().all(|note| note.kind != ReturnNoteKind::Mode);
            let news = returning.news(&self.sessions.version);
            let last_unread = returning.unread.last();
            let after = last_unread.map_or(0, |queued| number_of(&queued.queue_id));
            self.news = news
                .filter(|_| has_its_mode)
                .map(|news| News { news, after });
            self.to_give.extend(returning.unread);
            self.to_give.extend(returning.sent_since);
            if let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) {
                handle.return_notes = notes;
                handle.not_told_yet = Some((returning.unfinished, returning.settings));
            }
            self.show_messages(&mut live);
        }
        self.publish_as_it_is().await;
        self.give_what_waits().await;
    }

    async fn give_what_waits(&mut self) {
        while !self.is_stopping() && (self.news.is_some() || !self.to_give.is_empty()) {
            if self.is_held_back() {
                self.show_work();
                self.publish_as_it_is().await;
                self.sessions.note_held(&self.id).await;
                return;
            }
            self.give_next().await;
        }
        if self.is_stopping() {
            return;
        }
        self.send_next().await;
        self.show_work();
        self.nothing_left_to_tell();
        self.sessions.forget_return(&self.id).await;
    }

    async fn give_next(&mut self) {
        let next = self.to_give.front();
        let next = next.map(|queued| number_of(&queued.queue_id));
        let is_news = |news: &mut News| next.is_none_or(|next| next > news.after);
        if let Some(News { news, .. }) = self.news.take_if(is_news) {
            let mail = Mail::from_hub(self.sessions.computer_name.as_str(), news);
            let queued = self.numbered(String::new(), Vec::new(), Some(mail));
            self.publish("session.prompt_queued", shown(&queued));
            self.give_back(queued).await;
            self.show_work();
            self.nothing_left_to_tell();
        } else if let Some(queued) = self.to_give.pop_front() {
            self.give_back(queued).await;
            self.show_work();
        }
    }

    fn is_held_back(&mut self) -> bool {
        let mut live = self.sessions.live();
        if self.sessions.refuse_paused(&self.agent_id).is_ok() {
            return false;
        }
        self.waits_for_quota = true;
        if let Some(news) = &mut self.news {
            news.after = u64::MAX;
        }
        if let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) {
            let is_other = |note: &ReturnNote| note.kind != ReturnNoteKind::Quota;
            handle.return_notes.retain(is_other);
            handle.return_notes.push(ReturnNote::of_the_quota());
        }
        true
    }

    async fn give_what_was_held(&mut self, allowed: bool) -> Result<(), SessionError> {
        if !self.waits_for_quota {
            return Ok(());
        }
        self.sessions.refuse_paused(&self.agent_id)?;
        self.waits_for_quota = false;
        if !allowed {
            self.news = None;
            self.nothing_left_to_tell();
        }
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            let is_other = |note: &ReturnNote| note.kind != ReturnNoteKind::Quota;
            handle.return_notes.retain(is_other);
        }
        self.publish_as_it_is().await;
        self.give_what_waits().await;
        if self.waits_for_quota {
            return Err(SessionError::QuotaPaused);
        }
        Ok(())
    }

    async fn tell_to_go_on(&mut self) {
        let news = HubNews {
            event: HubEvent::NotUpdated,
            schedules: false,
            unanswered: false,
            idle: false,
        };
        let after = u64::MAX;
        self.news = Some(News { news, after });
        self.give_what_waits().await;
    }

    fn is_stopping(&self) -> bool {
        self.sessions.live().shutting_down
    }

    fn nothing_left_to_tell(&self) {
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.not_told_yet = None;
        }
    }

    async fn give_back(&mut self, mut queued: Queued) {
        if queued.command.is_some() {
            self.queue.push_back(queued);
            return;
        }
        let id = queued.queue_id.clone();
        let prompt = match &queued.mail {
            Some(mail) => Ok(Prompt::from(mail.to_prompt().as_str())),
            None => {
                let (text, pictures) = (&queued.text, &queued.pictures);
                self.sessions.with_attachments(text, pictures).await
            }
        };
        let given = match prompt {
            Ok(prompt) => self.deliver_with_kept_mail(&mut queued, prompt).await,
            Err(e) => {
                self.drop_queued(queued, Some(&e.to_string()));
                Err(e)
            }
        };
        if let Err(e) = given {
            self.sessions
                .log
                .error(&format!("Session {}: {id} not sent: {e}", self.id));
        }
    }

    async fn deliver_with_kept_mail(
        &mut self,
        queued: &mut Queued,
        mut prompt: Prompt,
    ) -> Result<(), SessionError> {
        let is_command = queued.mail.is_none() && prompt.text.starts_with('/');
        if !is_command && !queued.is_from_hub() {
            let kept = self.sessions.take_kept_mail(&self.id).await;
            (queued.note_ids, queued.notes) = kept.into_iter().unzip();
            prompt.text = with_notes(&queued.notes, &prompt.text);
        }
        let given = self.deliver(queued.clone(), &prompt).await;
        if given.is_err() {
            self.keep_notes(&queued.note_ids, KeptWhy::Later, false);
        }
        given
    }

    async fn forget_return_notes(&mut self) {
        let had_some = match self.sessions.live().entries.get_mut(&self.id) {
            Some(Entry::Running(handle)) => !std::mem::take(&mut handle.return_notes).is_empty(),
            _ => false,
        };
        if had_some {
            self.publish_as_it_is().await;
        }
    }

    async fn publish_as_it_is(&mut self) {
        let id = self.id.clone();
        let row = self.sessions.with_db(move |conn| db::find(conn, &id)).await;
        let row = row.and_then(|row| row.ok_or(SessionError::SessionNotFound));
        self.publish_updated(row).await;
    }

    fn publish(&self, kind: &str, data: Value) {
        self.sessions.publish(kind, Some(&self.id), data);
    }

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

    fn set_turn_running(&mut self, running: bool) {
        if running == self.turn_running {
            return;
        }
        self.turn_running = running;
        if running {
            self.stopping = false;
            self.checks_when_settled = false;
        }
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id) {
            handle.turn_running = running;
        }
        self.publish_state();
    }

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

    fn settings(&self) -> Settings {
        Settings {
            mode: self.mode.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }

    fn show_messages(&self, live: &mut Live) {
        let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) else {
            return;
        };
        let settings = self.settings();
        if self.waits_for_quota
            && let Some((_, wanted)) = &mut handle.not_told_yet
        {
            wanted.follow(&handle.settings, &settings);
        }
        handle.settings = settings;
        handle.unsaid = self.is_unsaid();
        let mut unread: Vec<&Queued> = self
            .unread
            .iter()
            .chain(&self.queue)
            .chain(&self.to_give)
            .chain(&self.handing)
            .filter(|queued| !queued.is_from_hub() && queued.of_team.is_none())
            .collect();
        unread.sort_by_key(|queued| number_of(&queued.queue_id));
        if !unread.iter().copied().eq(&handle.unread) {
            handle.unread = unread.into_iter().cloned().collect();
        }
    }

    fn show_work(&mut self) {
        let mut live = self.sessions.live();
        self.show_messages(&mut live);
        if let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) {
            handle.compacting = self.compacting;
            handle.has_unread = !self.unread.is_empty()
                || self.held.is_some()
                || !self.queue.is_empty()
                || (!self.to_give.is_empty() && !self.waits_for_quota)
                || self.handing.is_some();
        }
        self.stopped_at = if live.waited_for_without_work(&self.id) {
            self.stopped_at
                .or_else(|| Some(Instant::now() + self.sessions.stopped_after))
        } else {
            None
        };
    }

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
        if state == SessionState::Waiting && !self.is_worker {
            self.needs_you();
        }
    }

    fn why_failed(&self) -> Why {
        Why {
            by_user: self.user_spoke,
            quota_until: self.stopped_for_quota.map(|stop| stop.until),
            ..Why::default()
        }
    }

    fn needs_you(&self) {
        let why = Why {
            by_user: self.user_spoke,
            ..Why::default()
        };
        self.sessions.notify(&self.id, NoticeKind::NeedsYou, why);
    }

    fn forward(&self, event: &SessionEvent) {
        if let Some((kind, data)) = self.as_shown(event) {
            self.publish(&kind, data);
        }
    }

    fn forward_turn_end(&self, event: &SessionEvent, by_hub: bool) {
        if let Some((kind, mut data)) = self.as_shown(event) {
            if by_hub {
                data["byHub"] = json!(true);
            }
            self.publish(&kind, data);
        }
    }

    fn as_shown(&self, event: &SessionEvent) -> Option<(String, Value)> {
        let value = serde_json::to_value(event).ok()?;
        let kind = value["type"].as_str().unwrap_or_default().to_string();
        let mut data = value.get("data").cloned().unwrap_or_else(|| json!({}));
        if let Some(id) = data.get("requestId").and_then(Value::as_str) {
            data["requestId"] = json!(self.shown_id(id));
        }
        Some((format!("session.{kind}"), data))
    }

    async fn on_event(&mut self, event: SessionEvent) {
        let Some(event) = self.in_a_compaction_of_the_hub(event) else {
            return;
        };
        if let SessionEvent::TurnEnded(_) = event {
            self.release_held().await;
        }
        let event = self.with_what_the_lead_said(event);
        self.folder.push_event(&event);
        match &event {
            SessionEvent::History { items } => {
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
                let by_hub = std::mem::take(&mut self.hub_compacts) && *end != TurnEnd::Interrupted;
                let was_compaction = self.in_flight.contains(COMPACT.name());
                let in_background = !self.background.is_empty();
                let (stay, over) = std::mem::take(&mut self.open)
                    .into_iter()
                    .partition(|open| open.outlives(end, in_background));
                self.open = stay;
                for open in over {
                    self.cancel(&open.request.request_id);
                }
                self.forward_turn_end(&event, by_hub);
                self.mail_turn_over(match end {
                    TurnEnd::Done => MailEnd::Done,
                    TurnEnd::Error { .. } => MailEnd::Failed,
                    TurnEnd::Interrupted => MailEnd::Stopped,
                });
                if by_hub {
                    self.stop_is_leads = false;
                } else {
                    self.tell_turn_over(end).await;
                }
                self.user_spoke = false;
                self.set_turn_running(false);
                self.compacting = false;
                self.in_flight.clear();
                self.sessions.quotas().turn_ended(&self.agent_id);
                self.update_state();
                self.touch().await;
                if *end == TurnEnd::Done && !was_compaction {
                    self.compact_once_settled().await;
                }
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
            SessionEvent::Quota { windows, extra } => {
                self.sessions.quotas().observe(
                    &self.agent_id,
                    windows.clone(),
                    *extra,
                    self.started_at,
                );
            }
            SessionEvent::Background { items } => self.set_background(items.clone()),
            SessionEvent::Settled {} => {
                if std::mem::take(&mut self.checks_when_settled) {
                    self.compact_if_full().await;
                }
            }
            // A reply the agent sent between turns.
            SessionEvent::ReplyArrived {} => {
                self.stopped_at = None;
                self.sessions.result_to_see(&self.id, false).await;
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

    async fn tell_turn_over(&mut self, end: &TurnEnd) {
        let stopped = match end {
            TurnEnd::Done => {
                let by_user = self.user_spoke;
                self.sessions.result_to_see(&self.id, by_user).await;
                StoppedAs::Done
            }
            TurnEnd::Error { message } => {
                self.sessions
                    .attention_failed(&self.id, self.why_failed())
                    .await;
                StoppedAs::Failed(message.clone())
            }
            TurnEnd::Interrupted => StoppedAs::Interrupted,
        };
        self.count_stop(stopped).await;
    }

    async fn on_taken(&mut self, prompt_id: &str, mid_turn: bool) {
        if let Some(prompt) = take(&mut self.deferred, prompt_id) {
            self.show_sent(&prompt, mid_turn).await;
            if self.deferred.is_empty() {
                self.release_held().await;
            }
        } else if let Some(prompt) = take(&mut self.unread, prompt_id) {
            self.show_work();
            self.sessions.leave_out_of_the_list(&self.id, prompt_id);
            self.release_held().await;
            self.show_sent(&prompt, mid_turn).await;
            self.no_longer_unread(prompt_id);
        }
    }

    /// The agent may say so after the end of the turn the prompt was given in.
    async fn on_dropped(&mut self, prompt_id: &str, reason: Option<&str>) {
        let by_agent = reason.is_some() || !self.stopping;
        if let Some(prompt) = take(&mut self.unread, prompt_id) {
            self.show_work();
            let mail = Carried::by(&prompt);
            if !self.comes_back(&prompt) {
                self.drop_queued(prompt, reason);
            }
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

    async fn on_deferred(&mut self, prompt_id: &str) {
        let Some(mut prompt) = take(&mut self.unread, prompt_id) else {
            return;
        };
        self.show_work();
        self.sessions.leave_out_of_the_list(&self.id, prompt_id);
        prompt.deferred = true;
        let mail = Carried::by(&prompt);
        self.deferred.push(prompt);
        self.publish("session.prompt_deferred", json!({"queueId": prompt_id}));
        self.no_longer_unread(prompt_id);
        self.mail_deferred(mail).await;
        self.send_next().await;
    }

    async fn release_held(&mut self) {
        if let Some(prompt) = self.held.take() {
            self.show_sent(&prompt, false).await;
        }
    }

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

    async fn touch(&mut self) {
        let (id, now) = (self.id.clone(), self.sessions.clock.now());
        let stored = self
            .sessions
            .with_db(move |conn| db::touch(conn, &id, now))
            .await;
        self.publish_updated(stored).await;
    }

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
                _ => {}
            };
        }
        match command {
            Command::End { by_lead, grace } => {
                self.end_is_leads = by_lead;
                self.end(grace).await;
            }
            Command::StopForQuota { stop, grace } => {
                self.end(grace).await;
                self.ended_by = EndedBy::Agent;
                self.stopped_for_quota = Some(stop);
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
                let from_user = matches!(message.sender, Sender::User);
                let sent = self.prompt(message).await;
                if sent.is_ok() && !is_hub_news {
                    self.sessions.live().user_or_session_wrote(&self.id);
                }
                if sent.is_ok() && from_user {
                    self.forget_return_notes().await;
                }
                self.show_work();
                let _ = reply.send(sent);
            }
            Command::Run { cmd, reply } => {
                let queued = match self.give_what_was_held(false).await {
                    Ok(()) => self.run_command(cmd).await,
                    Err(e) => Err(e),
                };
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
                    self.forget_return_notes().await;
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
            Command::Context { reply } => self.tell_context(reply).await,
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
            Command::GoOn => self.tell_to_go_on().await,
            Command::ExtraAllowed => {
                if let Err(e) = self.give_what_was_held(true).await {
                    let id = &self.id;
                    let log = &self.sessions.log;
                    log.info(&format!("Session {id} still waits for its quota: {e}"));
                }
            }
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

    async fn count_end(&mut self, exit_reason: Option<&str>, was_returning: bool) {
        if !self.is_worker {
            return;
        }
        let exit_reason = exit_reason.filter(|_| !was_returning);
        let stopped = match (self.stopped_for_quota, exit_reason) {
            (Some(_), _) => StoppedAs::Failed(FOR_QUOTA.to_string()),
            (None, Some(reason)) => StoppedAs::Failed(reason.to_string()),
            (None, None) => StoppedAs::Ended,
        };
        let is_read = self.end_is_leads || self.sessions.is_leaving(&self.id, &self.agent_id);
        self.sessions
            .worker_stopped(&self.id, stopped, Now::default(), is_read)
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

    fn wait(&mut self, answer: Reply, then: Then) {
        self.waits.push(Box::pin(async move {
            Over::Reply(then, answer_of(answer).await)
        }));
    }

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

    async fn tell_context(&mut self, reply: ContextSender) {
        match self.live.context_parts().await {
            Ok(None) => {
                let _ = reply.send(Ok(None));
            }
            Ok(Some(answer)) => self.waits.push(Box::pin(async move {
                Over::Context(reply, answer_of(answer).await)
            })),
            Err(e) => {
                let _ = reply.send(Err(agent_error(e)));
            }
        }
    }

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

    /// `history` is not enough when empty: an agent that cannot read its record gives that too.
    fn is_unsaid(&self) -> bool {
        !self.was_told
            && self.history.is_none()
            && !self.turn_running
            && self.folder.items().is_empty()
    }

    fn is_empty(&self) -> bool {
        self.is_unsaid() && self.waiting().is_empty()
    }

    async fn interrupt(&mut self, by_lead: bool, reply: oneshot::Sender<Result<(), SessionError>>) {
        self.sessions.live().user_stopped(&self.id);
        if !self.turn_running && self.unread.is_empty() && self.queue.is_empty() {
            let _ = reply.send(Ok(()));
            return;
        }
        let sent = self.live.interrupt().await;
        let dropped = std::mem::take(&mut self.queue);
        self.show_work();
        for queued in dropped {
            self.sessions
                .leave_out_of_the_list(&self.id, &queued.queue_id);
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
                let _ = reply.send(Err(agent_error(e)));
            }
        }
    }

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

    fn send_now_failed(&mut self, force: bool, err: DriverError) {
        if matches!(err, DriverError::Exited) {
            return;
        }
        if force {
            self.end_send_now(Err(agent_error(err)));
        } else if let Some(sending) = &mut self.sending
            && let Some(force_at) = &mut sending.force_at
        {
            *force_at = Instant::now();
        }
    }

    fn send_now_due(&self) -> Option<Instant> {
        let sending = self.sending.as_ref()?;
        // A Stop makes the agent give the prompts back; forcing would start it again.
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
        // Forcing would stop the agent's compaction.
        if due && !self.compacting && !self.ending {
            self.ask_send_now(true).await;
        }
    }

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

    async fn agent_name(&mut self) -> String {
        let id = self.id.clone();
        match self.sessions.with_db(move |conn| db::find(conn, &id)).await {
            Ok(Some(row)) => row.agent_name,
            _ => "The agent".to_string(),
        }
    }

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
                let _ = reply.send(Err(agent_error(e)));
            }
        }
    }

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

    /// The message goes first: an agent told no before it has it goes on without reading it.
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

    fn on_reply(&mut self, then: Then, result: Option<Result<(), DriverError>>) {
        match then {
            Then::SendNow { number, force } => {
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
                        Err(agent_error(e))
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
                    Some(Err(e)) => Err(agent_error(e)),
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

    fn cancel(&mut self, request_id: &str) {
        self.close(request_id, RequestOutcome::Cancelled, None);
    }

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

    async fn prompt(&mut self, message: Message) -> Result<String, SessionError> {
        let said = message.said_by_user().filter(|_| self.is_worker);
        let queue_id = self.hand_over(message).await?;
        if let Some(said) = said {
            self.sessions.user_said(&self.id, said).await;
        }
        Ok(queue_id)
    }

    async fn hand_over(&mut self, message: Message) -> Result<String, SessionError> {
        if self.is_stopping() {
            return Err(SessionError::ShuttingDown);
        }
        if !message.is_hub_news() {
            self.give_what_was_held(false).await?;
        }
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
        let by_user = matches!(sender, Sender::User);
        let mail = match sender {
            Sender::User | Sender::Hub => None,
            Sender::Session(mail) => Some(*mail),
        };
        let is_scheduled = |mail: &Mail| mail.kind == Some(MailKind::Schedule);
        let is_silent = mail.as_ref().is_some_and(is_scheduled);
        prompt.text = with_notes(&notes, &prompt.text);
        let taken = note_ids.clone();
        let queued = Queued {
            notes,
            note_ids,
            of_team,
            is_silent,
            by_user,
            ..self.numbered(text, pictures, mail)
        };
        let queue_id = queued.queue_id.clone();
        let given = self.give(queued, &prompt).await;
        if given.is_err() {
            self.keep_notes(&taken, KeptWhy::Later, false);
        }
        given.map(|()| queue_id)
    }

    fn numbered(&mut self, text: String, pictures: Vec<String>, mail: Option<Mail>) -> Queued {
        self.prompts += 1;
        Queued {
            queue_id: format!("p{}", self.prompts),
            text,
            pictures,
            mail,
            command: None,
            deferred: false,
            notes: Vec::new(),
            note_ids: Vec::new(),
            of_team: None,
            is_silent: false,
            by_user: false,
        }
    }

    async fn give(&mut self, queued: Queued, prompt: &Prompt) -> Result<(), SessionError> {
        if !queued.is_silent {
            self.publish("session.prompt_queued", shown(&queued));
        }
        self.deliver(queued, prompt).await
    }

    async fn deliver(&mut self, queued: Queued, prompt: &Prompt) -> Result<(), SessionError> {
        self.start_handing(&queued);
        if gives_title(&queued) && !queued.is_silent {
            self.title_if_untitled(&queued.text).await;
        }
        if let Some(over) = self.stopped_first(&queued) {
            return over;
        }
        if !self.turn_running && self.unread.is_empty() {
            return self.send(queued, prompt).await;
        }
        let added = self.live.add_prompt(&queued.queue_id, prompt).await;
        self.handing = None;
        match added {
            Ok(()) => {
                self.mail_waits(&queued);
                let queued = self.show_taken(queued).await;
                self.unread.push(queued);
                Ok(())
            }
            Err(DriverError::Exited) if queued.mail.is_none() => {
                self.unread.push(queued);
                Ok(())
            }
            Err(e) => {
                self.refused(queued);
                Err(self.command_error(e))
            }
        }
    }

    async fn show_taken(&mut self, mut queued: Queued) -> Queued {
        if std::mem::take(&mut queued.is_silent) {
            self.publish("session.prompt_queued", shown(&queued));
            if gives_title(&queued) {
                self.title_if_untitled(&queued.text).await;
            }
        }
        queued
    }

    fn start_handing(&mut self, queued: &Queued) {
        self.handing = Some(queued.clone());
        self.show_work();
    }

    fn may_be_given(&mut self) -> bool {
        let mut live = self.sessions.live();
        if live.shutting_down {
            return false;
        }
        self.was_told = true;
        if let Some(Entry::Running(handle)) = live.entries.get_mut(&self.id) {
            handle.unsaid = false;
        }
        true
    }

    fn stopped_first(&mut self, queued: &Queued) -> Option<Result<(), SessionError>> {
        if self.may_be_given() {
            return None;
        }
        self.handing = None;
        if !self.comes_back(queued) {
            self.drop_queued(queued.clone(), None);
            return Some(Err(SessionError::ShuttingDown));
        }
        if queued.command.is_some() {
            self.queue.push_front(queued.clone());
        } else {
            self.unread.push(queued.clone());
        }
        Some(Ok(()))
    }

    fn refused(&mut self, queued: Queued) {
        self.show_work();
        self.sessions
            .leave_out_of_the_list(&self.id, &queued.queue_id);
        self.drop_queued(queued, None);
    }

    async fn run_command(&mut self, cmd: HubCommand) -> Result<String, SessionError> {
        if self.is_stopping() {
            return Err(SessionError::ShuttingDown);
        }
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
            is_silent: false,
            by_user: false,
        };
        if self.turn_running || !self.unread.is_empty() || !self.queue.is_empty() {
            self.queue.push_back(queued);
            return Ok(queue_id);
        }
        self.send(queued, &Prompt::default())
            .await
            .map(|()| queue_id)
    }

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
        self.show_work();
        self.sessions.leave_out_of_the_list(&self.id, queue_id);
        self.publish("session.prompt_dropped", json!({"queueId": queue_id}));
        Ok(())
    }

    fn comes_back(&self, queued: &Queued) -> bool {
        let kept = self.sessions.live().kept_messages(&self.id);
        kept.is_some_and(|ids| ids.contains(&queued.queue_id))
    }

    async fn send_next(&mut self) {
        if self.is_stopping() {
            return;
        }
        while !self.turn_running && self.unread.is_empty() && !self.ending {
            let Some(queued) = self.queue.pop_front() else {
                return;
            };
            if self.send(queued, &Prompt::default()).await.is_ok() {
                return;
            }
        }
    }

    async fn send(&mut self, queued: Queued, prompt: &Prompt) -> Result<(), SessionError> {
        self.start_handing(&queued);
        if let Some(over) = self.stopped_first(&queued) {
            return over;
        }
        let sent = match &queued.command {
            Some(cmd) => self.live.run_command(cmd).await,
            None => self.live.prompt(prompt).await,
        };
        self.handing = None;
        match sent {
            Ok(()) => {
                if let Some(Entry::Running(handle)) = self.sessions.live().entries.get_mut(&self.id)
                {
                    handle.turn_running = true;
                }
                self.show_work();
                self.sessions
                    .leave_out_of_the_list(&self.id, &queued.queue_id);
                let queued = self.show_taken(queued).await;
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
                self.refused(queued);
                Err(self.command_error(e))
            }
        }
    }

    async fn show_sent(&mut self, queued: &Queued, mid_turn: bool) {
        let mut data = shown(queued);
        if mid_turn {
            data["midTurn"] = json!(true);
        }
        self.publish("session.user_message", data);
        self.user_spoke |= queued.by_user;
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

    fn drop_queued(&mut self, queued: Queued, reason: Option<&str>) {
        if queued.is_silent {
            return;
        }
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

    fn waiting(&self) -> Vec<&Queued> {
        let mut waiting: Vec<&Queued> = self
            .unread
            .iter()
            .chain(&self.deferred)
            .chain(&self.held)
            .chain(&self.queue)
            .chain(&self.to_give)
            .collect();
        waiting.sort_by_key(|queued| number_of(&queued.queue_id));
        waiting
    }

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

    /// A deferred prompt is not dropped: the agent still reads it once resumed.
    async fn finish(mut self, reason: Option<String>) {
        drop(self.launch.take());
        if self.turn_running {
            self.sessions.quotas().turn_ended(&self.agent_id);
        }
        if self.sending.take().is_some() {
            self.publish("session.send_now", json!({"sending": false}));
        }
        self.release_held().await;
        self.mail_turn_over(MailEnd::Failed);
        let mut left = std::mem::take(&mut self.unread);
        left.extend(std::mem::take(&mut self.queue));
        left.extend(std::mem::take(&mut self.to_give));
        left.sort_by_key(|queued| number_of(&queued.queue_id));
        let why = self.sessions.why_ended(&self.agent_id);
        for queued in left {
            self.user_spoke |= queued.by_user;
            let mail = Carried::by(&queued);
            if !self.comes_back(&queued) {
                self.drop_queued(queued, None);
            }
            self.keep_carried(mail, why).await;
        }
        self.keep_all_to_give_again(why).await;
        self.sessions.close_mail_left_with_agent(&self.id, why);
        let kept = self.sessions.live().kept_messages(&self.id).is_some();
        for open in std::mem::take(&mut self.open) {
            self.cancel(&open.request.request_id);
        }
        self.set_asks(Vec::new());
        self.waits.clear();
        self.later.clear();
        self.commands.close();
        let exit_reason = match self.ended_by {
            EndedBy::Agent => self
                .stopped_for_quota
                .map(|stop| stop.reason.to_string())
                .or(reason),
            EndedBy::User => None,
        };
        let was_returning = self.sessions.live().is_returning(&self.id);
        if self.ready && !was_returning && self.ended_by == EndedBy::Agent && exit_reason.is_some()
        {
            self.sessions
                .attention_failed(&self.id, self.why_failed())
                .await;
        }
        if kept {
            let mut live = self.sessions.live();
            live.entries.remove(&self.id);
            live.publish_waiting();
            return;
        }
        self.count_end(exit_reason.as_deref(), was_returning).await;
        if was_returning || self.waits_for_quota {
            self.sessions.forget_return(&self.id).await;
        }
        let view = self
            .sessions
            .ended_view(&self.id, exit_reason.clone())
            .await;
        let mut live = self.sessions.live();
        live.entries.remove(&self.id);
        let returning = live.returning.remove(&self.id);
        let not_sent = returning.map(|one| self.sessions.drop_messages(&self.id, &one));
        live.publish_waiting();
        live.ended.insert(
            self.id.clone(),
            EndedInfo {
                by: self.ended_by,
                exit_reason,
                not_sent: not_sent.unwrap_or_default(),
            },
        );
        let counters = live.counters.entry(self.id.clone()).or_default();
        counters.prompts = counters.prompts.max(self.prompts);
        if let Some(view) = view {
            let data = serde_json::to_value(view).unwrap_or_default();
            self.sessions
                .publish("session.updated", Some(&self.id), data);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LiveRename {
    Done,
    NotSupported,
    Failed(String),
}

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

fn context_told(
    result: Option<Result<ContextParts, DriverError>>,
) -> Result<Option<ContextParts>, SessionError> {
    match result {
        None => Err(SessionError::AgentError(
            "no reply about the context within 8s".to_string(),
        )),
        Some(Ok(context)) => Ok(Some(context).filter(|context| !context.parts.is_empty())),
        Some(Err(e)) => Err(agent_error(e)),
    }
}

fn agent_error(err: DriverError) -> SessionError {
    match err {
        DriverError::Exited => SessionError::SessionEnded,
        DriverError::Rejected(reason) | DriverError::Protocol(reason) => {
            SessionError::AgentError(reason)
        }
        other => SessionError::AgentError(super::driver_reason(&other)),
    }
}

pub(super) fn shown(queued: &Queued) -> Value {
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

pub(super) fn said_by_user(text: &str) -> String {
    if text.is_empty() { PICTURE_TITLE } else { text }.to_string()
}

fn gives_title(queued: &Queued) -> bool {
    let is_hub_news = queued.mail.as_ref().is_some_and(|mail| mail.hub.is_some());
    let is_empty = queued.text.trim().is_empty() && queued.pictures.is_empty();
    !is_hub_news && !is_empty
}

fn take(prompts: &mut Vec<Queued>, queue_id: &str) -> Option<Queued> {
    let at = prompts
        .iter()
        .position(|prompt| prompt.queue_id == queue_id)?;
    Some(prompts.remove(at))
}

pub(super) fn number_of(queue_id: &str) -> u64 {
    queue_id.trim_start_matches('p').parse().unwrap_or(u64::MAX)
}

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
