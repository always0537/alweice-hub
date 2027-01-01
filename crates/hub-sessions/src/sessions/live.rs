use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use hub_agent_base::AgentEnv;
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, BackgroundItem, ContextParts, DriverError, ExistingSession,
    HubCommand, LiveSession, MAX_PICTURES, Mail, PluginSwitches, Prompt, StartSpec, UNSUPPORTED,
    Variables, picture_media_type, title_without_attachments, with_pictures,
};
use hub_base::stop::StopReason;
use hub_folders::Follower;
use hub_live::caller::{Owner, new_owner};
use hub_live::still_working::StillWorking;
use hub_live::tool::Asker;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::actor::asks::{Ask, HandedBy};
use super::actor::lead_answers::LeadAnswer;
use super::actor::{self, Command, Message, Sender, Snapshot, said_by_user};
use super::leaving::Leaving;
use super::returns::{Parked, ReturnNote, Returning, Settings, Unfinished};
use super::runs::ScheduleName;
use super::stopping::{Names, Stopping};
use super::team_mail::Followed;
use super::teams::TeamMember;
use super::view::{Facts, Now};
use super::{
    Caller, DRIVER_TIMEOUT, Launch, Queued, SessionError, SessionState, SessionView, Sessions,
    TIMEOUT_REASON, db, driver_reason, off_db,
};
use crate::agent_mcp::LaunchTicket;
use crate::attachments;
use crate::variables::Values;

#[cfg(test)]
pub(crate) mod tests;

const TITLE_CHARS: usize = 80;

pub(super) const END_GRACE: Duration = Duration::from_secs(10);

const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

const KILL_BEFORE_LIMIT: Duration = Duration::from_millis(500);

/// Below the 5 seconds systemd gives the service to stop (`TimeoutStopSec`).
const SHUTDOWN_LIMIT: Duration = Duration::from_millis(3900);

#[derive(Debug, Clone, Copy)]
pub(crate) struct QuotaStop {
    pub reason: &'static str,
    pub until: i64,
}

#[derive(Default)]
pub(super) struct Live {
    pub entries: HashMap<String, Entry>,
    pub returning: HashMap<String, Returning>,
    pub parked: Vec<Parked>,
    pub ended: HashMap<String, EndedInfo>,
    pub counters: HashMap<String, Counters>,
    pub mails: HashMap<String, HashMap<String, Followed>>,
    pub removing: HashMap<String, usize>,
    pub deleting: HashMap<String, usize>,
    pub shutting_down: bool,
    pub stopped_by: Option<Instant>,
    pub asked_to_stop: bool,
    pub waiting: watch::Sender<Vec<StillWorking>>,
}

pub(super) enum Entry {
    Starting {
        agent_id: String,
        owner: Owner,
        in_list: bool,
        done: watch::Receiver<()>,
    },
    Running(Box<Handle>),
}

#[derive(Clone)]
pub(super) struct Handle {
    pub agent_id: String,
    pub owner: Owner,
    pub commands: mpsc::UnboundedSender<Command>,
    pub state: SessionState,
    pub turn_running: bool,
    pub background: Vec<BackgroundItem>,
    pub asks: Vec<Ask>,
    pub compacting: bool,
    pub has_unread: bool,
    pub unread: Vec<Queued>,
    pub unsaid: bool,
    pub settings: Settings,
    pub return_notes: Vec<ReturnNote>,
    pub not_told_yet: Option<(Unfinished, Settings)>,
    pub names: Names,
    pub stopping: Stopping,
    pub ending: bool,
    pub switches: BTreeMap<String, bool>,
    pub ended: watch::Receiver<()>,
}

impl Handle {
    fn works(&self) -> bool {
        self.turn_running || !self.background.is_empty()
    }
}

pub(super) struct Started {
    pub live: Box<dyn LiveSession>,
    pub is_new: bool,
    /// A moment just before the start: the CLI may have read its account at any time after it.
    pub at: Instant,
    pub switches: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhilePaused {
    Start,
    Refuse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndedBy {
    User,
    Agent,
}

#[derive(Debug, Clone)]
pub(super) struct EndedInfo {
    pub by: EndedBy,
    pub exit_reason: Option<String>,
    pub not_sent: Vec<Queued>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Counters {
    pub generation: u32,
    pub prompts: u64,
}

pub(super) struct Opening<'a> {
    pub id: String,
    pub agent_id: &'a str,
    pub cwd: &'a str,
    pub title: String,
    pub title_by_user: bool,
    pub lead: Option<TeamMember>,
    pub schedule: Option<ScheduleName>,
    pub has_prompt: bool,
}

pub(super) struct StartGuard<'a> {
    sessions: &'a Sessions,
    id: String,
    owner: Owner,
    armed: bool,
    done: watch::Sender<()>,
}

pub(super) struct StartedAgain {
    row: db::Row,
    facts: Facts,
    started: Started,
    launch: Option<LaunchTicket>,
}

impl StartGuard<'_> {
    pub(super) fn park(mut self) {
        self.armed = false;
        self.sessions.live().parked.push(Parked {
            id: self.id.clone(),
            done: self.done.clone(),
        });
    }

    pub(super) fn give_up(mut self, live: &mut Live) {
        self.armed = false;
        live.entries.remove(&self.id);
    }
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut live = self.sessions.live();
            if let Some(Entry::Starting { .. }) = live.entries.get(&self.id) {
                live.entries.remove(&self.id);
            }
            if !live.shutting_down {
                live.returning.remove(&self.id);
            }
        }
    }
}

pub(super) fn title_of(text: &str) -> String {
    let typed = title_without_attachments(text);
    let text = if typed.is_empty() { text } else { &typed };
    let line = text.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.chars().take(TITLE_CHARS).collect()
}

const FOLDER_VARIABLE: &str = "ALWEICE_HUB_SESSION";

fn with_the_hub(Variables(mut variables): Variables, data_dir: &Path) -> Variables {
    variables.retain(|name, _| !hub_platform::same_variable(name, FOLDER_VARIABLE));
    let folder = data_dir.to_string_lossy().into_owned();
    variables.insert(FOLDER_VARIABLE.to_string(), folder);
    Variables(variables)
}

impl Sessions {
    pub(super) fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn state_of(&self, id: &str) -> Now {
        let live = self.live();
        if let Some(returning) = live.returning.get(id) {
            return Now {
                returning: true,
                ..Now::started_by(&returning.owner)
            };
        }
        match live.entries.get(id) {
            Some(Entry::Running(handle)) => Now {
                state: handle.state,
                turn_running: handle.turn_running,
                background: handle.background.clone(),
                return_notes: handle.return_notes.clone(),
                ..Now::started_by(&handle.owner)
            },
            Some(Entry::Starting { owner, .. }) => Now::started_by(owner),
            None => Now::ended(
                live.ended
                    .get(id)
                    .filter(|e| e.by == EndedBy::Agent)
                    .and_then(|e| e.exit_reason.clone()),
            ),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn turn_running(&self, agent_id: &str) -> bool {
        self.live().entries.values().any(|entry| match entry {
            Entry::Running(handle) => handle.agent_id == agent_id && handle.turn_running,
            Entry::Starting { .. } => false,
        })
    }

    pub(crate) fn working(&self, agent_id: &str) -> bool {
        self.live().entries.values().any(|entry| match entry {
            Entry::Running(handle) => handle.agent_id == agent_id && handle.works(),
            Entry::Starting { .. } => false,
        })
    }

    /// Ends the CLI, not only its turn: work in its background would go on, and start turns when it
    /// is done.
    pub(crate) fn stop_work(&self, agent_id: &str, stop: QuotaStop) -> usize {
        let mut stopped = 0;
        let mut live = self.live();
        for entry in live.entries.values_mut() {
            if let Entry::Running(handle) = entry
                && handle.agent_id == agent_id
                && !handle.ending
                && handle.works()
            {
                handle.begin_to_end();
                let grace = SHUTDOWN_GRACE;
                let _ = handle.commands.send(Command::StopForQuota { stop, grace });
                stopped += 1;
            }
        }
        live.publish_waiting();
        stopped
    }

    pub(crate) fn allow_extra(&self, agent_id: &str) {
        if !self.quotas.allow_extra(self, agent_id) {
            return;
        }
        for entry in self.live().entries.values() {
            if let Entry::Running(handle) = entry
                && handle.agent_id == agent_id
            {
                let _ = handle.commands.send(Command::ExtraAllowed);
            }
        }
    }

    pub(super) fn refuse_paused(&self, agent_id: &str) -> Result<(), SessionError> {
        match self.quotas.paused(agent_id) {
            Some(_) => Err(SessionError::QuotaPaused),
            None => Ok(()),
        }
    }

    fn refuse_paused_session(&self, id: &str) -> Result<(), SessionError> {
        let agent_id = match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => handle.agent_id.clone(),
            Some(Entry::Starting { agent_id, .. }) => agent_id.clone(),
            None => return Ok(()),
        };
        self.refuse_paused(&agent_id)
    }

    pub(super) async fn settle(&self, id: &str) -> Option<Handle> {
        loop {
            let mut done = match self.live().entries.get(id) {
                None => return None,
                Some(Entry::Running(handle)) => return Some((**handle).clone()),
                Some(Entry::Starting { done, .. }) => done.clone(),
            };
            let _ = done.changed().await;
        }
    }

    pub(super) fn register_start(
        &self,
        id: &str,
        agent_id: &str,
        owner: Owner,
        in_list: bool,
        removing: SessionError,
    ) -> Result<Option<StartGuard<'_>>, SessionError> {
        let (sender, receiver) = watch::channel(());
        let mut live = self.live();
        if live.shutting_down {
            return Err(SessionError::ShuttingDown);
        }
        if live.removing.contains_key(agent_id) {
            return Err(removing);
        }
        if live.deleting.contains_key(id) {
            return Err(SessionError::SessionNotFound);
        }
        if live.entries.contains_key(id) {
            return Ok(None);
        }
        live.entries.insert(
            id.to_string(),
            Entry::Starting {
                agent_id: agent_id.to_string(),
                owner: owner.clone(),
                in_list,
                done: receiver,
            },
        );
        live.counters.entry(id.to_string()).or_default().generation += 1;
        Ok(Some(StartGuard {
            sessions: self,
            id: id.to_string(),
            owner,
            armed: true,
            done: sender,
        }))
    }

    pub(super) fn unpark(&self, id: &str) -> Option<StartGuard<'_>> {
        let mut live = self.live();
        let at = live.parked.iter().position(|parked| parked.id == id)?;
        let parked = live.parked.remove(at);
        let Some(Entry::Starting { owner, .. }) = live.entries.get(id) else {
            return None;
        };
        Some(StartGuard {
            sessions: self,
            id: parked.id,
            owner: owner.clone(),
            armed: true,
            done: parked.done,
        })
    }

    pub(super) async fn start_live(
        &self,
        env: &AgentEnv,
        agent_id: &str,
        kind: &str,
        dir: Option<&str>,
        spec: StartSpec,
    ) -> Result<Started, SessionError> {
        let driver = self.driver(kind).unwrap_or(&UNSUPPORTED);
        let ctx = AgentCtx {
            env,
            dir: dir.map(Path::new),
        };
        let mut stopping = self.stopping.subscribe();
        let is_new = spec.resume.is_none();
        let at = Instant::now();
        let start = async {
            let plugins = self.plugins_for(agent_id, &spec.cwd).await?;
            let switches = plugins.as_ref().map(|plugins| plugins.switches.clone());
            let variables = with_the_hub(self.variables_for(agent_id).await?, &self.data_dir);
            let spec = StartSpec {
                plugins,
                variables,
                ..spec
            };
            let live = driver.start(ctx, spec).await?;
            Ok::<_, DriverError>(Started {
                live,
                is_new,
                at,
                switches: switches.unwrap_or_default(),
            })
        };
        tokio::select! {
            started = tokio::time::timeout(DRIVER_TIMEOUT, start) => match started {
                Err(_) => Err(SessionError::AgentStartFailed(TIMEOUT_REASON.to_string())),
                Ok(started) => {
                    started.map_err(|e| SessionError::AgentStartFailed(driver_reason(&e)))
                }
            },
            _ = stopping.wait_for(|stopping| *stopping) => Err(SessionError::ShuttingDown),
        }
    }

    async fn plugins_for(
        &self,
        agent_id: &str,
        cwd: &Path,
    ) -> Result<Option<PluginSwitches>, DriverError> {
        match self.launch_plugins.get() {
            Some(plugins) => plugins
                .for_launch(agent_id, cwd)
                .await
                .map_err(DriverError::Plugins),
            None => Ok(None),
        }
    }

    async fn variables_for(&self, agent_id: &str) -> Result<Variables, DriverError> {
        let values = self.db.call(|conn| Values::read(conn)).await;
        Ok(values.map_err(DriverError::Variables)?.of(agent_id))
    }

    pub async fn variables_of(&self, agent_id: &str) -> Result<Variables, String> {
        let variables = self.variables_for(agent_id).await;
        variables.map_err(|e| driver_reason(&e))
    }

    pub fn switches_of(&self, id: &str) -> Option<BTreeMap<String, bool>> {
        match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => Some(handle.switches.clone()),
            _ => None,
        }
    }

    pub(super) fn run_actor(
        &self,
        mut guard: StartGuard<'_>,
        agent_id: &str,
        started: Started,
        launch: Option<LaunchTicket>,
        kind: &str,
        view: &SessionView,
    ) -> mpsc::UnboundedSender<Command> {
        let id = guard.id.clone();
        let (commands, receiver) = mpsc::unbounded_channel();
        let (ended_tx, ended_rx) = watch::channel(());
        let counters = {
            let mut state = self.live();
            state.entries.insert(
                id.clone(),
                Entry::Running(Box::new(Handle {
                    agent_id: agent_id.to_string(),
                    owner: guard.owner.clone(),
                    commands: commands.clone(),
                    state: SessionState::Running,
                    turn_running: false,
                    background: Vec::new(),
                    asks: Vec::new(),
                    compacting: false,
                    has_unread: false,
                    unread: Vec::new(),
                    unsaid: started.is_new,
                    settings: Settings::default(),
                    return_notes: Vec::new(),
                    not_told_yet: None,
                    names: Names {
                        title: view.title.clone(),
                        agent: view.agent_name.clone(),
                    },
                    stopping: Stopping::default(),
                    ending: false,
                    switches: started.switches,
                    ended: ended_rx,
                })),
            );
            state.ended.remove(&id);
            let counters = state.counters.get(&id).copied().unwrap_or_default();
            let data = serde_json::to_value(view).unwrap_or_default();
            self.publish(kind, Some(&id), data);
            counters
        };
        guard.armed = false;
        drop(guard);
        let actor = actor::Actor::new(
            self.clone(),
            id,
            agent_id.to_string(),
            started.live,
            started.is_new,
            started.at,
            launch,
            receiver,
            ended_tx,
            counters,
        );
        tokio::spawn(actor.run());
        commands
    }

    pub async fn create(
        &self,
        agent_id: &str,
        cwd: &str,
        text: &str,
    ) -> Result<SessionView, SessionError> {
        self.create_as(agent_id, cwd, text, Caller::Here)
            .await
            .map(|(view, _)| view)
    }

    pub(crate) async fn create_as(
        &self,
        agent_id: &str,
        cwd: &str,
        text: &str,
        caller: Caller,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        let this = self.clone();
        let (agent_id, cwd, text) = (agent_id.to_string(), cwd.to_string(), text.to_string());
        tokio::spawn(async move {
            let owner = new_owner(&caller);
            let launch = owner.launch();
            let view = this.create_now(&agent_id, &cwd, &text, owner).await?;
            Ok((view, launch))
        })
        .await
        .map_err(db::internal)?
    }

    pub(super) async fn open_new(
        &self,
        opening: Opening<'_>,
        owner: Owner,
    ) -> Result<(SessionView, mpsc::UnboundedSender<Command>), SessionError> {
        if self.live().shutting_down {
            return Err(SessionError::ShuttingDown);
        }
        let env = self.env()?;
        let agent = self.usable_agent(env, opening.agent_id).await?;
        if opening.has_prompt {
            self.refuse_paused(&agent.id)?;
        }
        let folder: PathBuf = self.working_folder(env, opening.cwd).await?;
        let id = opening.id;
        let guard = self
            .register_start(&id, &agent.id, owner, false, SessionError::AgentNotFound)?
            .ok_or_else(|| SessionError::Internal("a new session id is taken".to_string()))?;
        let launch = self
            .prepare_launch(
                &guard,
                &agent.id,
                &agent.kind,
                &folder,
                opening.schedule.is_some(),
            )
            .await;
        let spec = StartSpec {
            cwd: folder.clone(),
            resume: None,
            agent_mcp: agent_mcp_spec(launch.as_ref()),
            plugins: None,
            variables: Variables::default(),
        };
        let mut started = self
            .start_live(env, &agent.id, &agent.kind, agent.dir.as_deref(), spec)
            .await?;
        if let Err(e) = self.still_wanted(&agent.id, SessionError::AgentNotFound) {
            started.live.kill();
            return Err(e);
        }
        let new = db::NewSession {
            id: id.clone(),
            agent_id: agent.id.clone(),
            agent_session_id: started.live.agent_session_id().to_string(),
            cwd: folder.to_string_lossy().into_owned(),
            title: opening.title,
            title_by_user: opening.title_by_user,
            updated_at: self.clock.now(),
            lead: opening.lead,
            schedule: opening.schedule,
        };
        let row = match self.with_db(move |conn| db::insert(conn, &new)).await {
            Ok(row) => row,
            Err(e @ (SessionError::AgentNotFound | SessionError::BadLead)) => {
                started.live.kill();
                return Err(e);
            }
            Err(other) => {
                started.live.kill();
                return Err(SessionError::Internal(other.to_string()));
            }
        };
        self.quotas.sessions_changed();
        let facts = self.facts_of(&row).await?;
        let view = row.view(Now::started_by(&guard.owner), &facts);
        let commands = self.run_actor(guard, &agent.id, started, launch, "session.added", &view);
        let follower = Follower::Session(view.id.clone());
        self.folders.track(&follower, &folder);
        Ok((view, commands))
    }

    async fn create_now(
        &self,
        agent_id: &str,
        cwd: &str,
        text: &str,
        owner: Owner,
    ) -> Result<SessionView, SessionError> {
        let has_prompt = !text.trim().is_empty();
        let opening = Opening {
            id: ulid::Ulid::new().to_string(),
            agent_id,
            cwd,
            title: if has_prompt {
                title_of(text)
            } else {
                String::new()
            },
            title_by_user: false,
            lead: None,
            schedule: None,
            has_prompt,
        };
        let (view, commands) = self.open_new(opening, owner).await?;
        if !has_prompt {
            return Ok(view);
        }
        let (reply, answer) = oneshot::channel();
        let message = Message {
            text: text.to_string(),
            pictures: Vec::new(),
            sender: Sender::User,
            given: Prompt::from(text),
            of_team: None,
        };
        let prompt = Command::Prompt { message, reply };
        if commands.send(prompt).is_ok()
            && let Ok(Err(e)) = answer.await
        {
            self.log
                .error(&format!("Session {}: first prompt not sent: {e}", view.id));
        }
        Ok(view)
    }

    pub(super) async fn ask<T>(
        &self,
        id: &str,
        command: impl FnOnce(oneshot::Sender<Result<T, SessionError>>) -> Command,
    ) -> Result<T, SessionError> {
        if let Some(handle) = self.settle(id).await {
            let (reply, answer) = oneshot::channel();
            if handle.commands.send(command(reply)).is_ok() {
                return answer.await.unwrap_or(Err(SessionError::SessionEnded));
            }
        }
        let key = id.to_string();
        match self.with_db(move |conn| db::find(conn, &key)).await? {
            Some(_) => Err(SessionError::SessionEnded),
            None => Err(SessionError::SessionNotFound),
        }
    }

    pub(super) async fn list_through(
        &self,
        id: &str,
        agent_id: &str,
        cwd: &Path,
    ) -> Option<Vec<ExistingSession>> {
        let commands = match self.live().entries.get(id) {
            Some(Entry::Running(handle)) if handle.agent_id == agent_id => handle.commands.clone(),
            _ => return None,
        };
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await
            .ok()??;
        if hub_platform::dir_key(Path::new(&row.cwd)) != hub_platform::dir_key(cwd) {
            return None;
        }
        let (reply, answer) = oneshot::channel();
        commands.send(Command::ListExisting { reply }).ok()?;
        answer.await.ok()?
    }

    pub async fn take_over(
        &self,
        id: &str,
        caller: Caller,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        self.ask(id, |reply| Command::TakeOver { caller, reply })
            .await
    }

    pub(super) fn publish_updated(&self, view: &mut SessionView) {
        let mut live = self.live();
        view.returning = live.is_returning(&view.id);
        if view.state != SessionState::Ended
            && let Some(Entry::Running(handle)) = live.entries.get_mut(&view.id)
        {
            view.owner = Some(handle.owner.label());
            view.return_notes.clone_from(&handle.return_notes);
            view.asks.clone_from(&handle.asks);
            handle.names = Names {
                title: view.title.clone(),
                agent: view.agent_name.clone(),
            };
            live.publish_waiting();
        }
        let data = serde_json::to_value(&*view).unwrap_or_default();
        self.publish("session.updated", Some(&view.id), data);
    }

    pub(super) async fn live_items(&self, id: &str) -> Option<Snapshot> {
        let handle = self.settle(id).await?;
        let (reply, answer) = oneshot::channel();
        handle.commands.send(Command::Items { reply }).ok()?;
        answer.await.ok()
    }
}

impl Sessions {
    pub async fn prompt(
        &self,
        id: &str,
        text: &str,
        pictures: &[String],
    ) -> Result<String, SessionError> {
        self.prompt_from(Sender::User, id, text, pictures).await
    }

    pub(super) async fn prompt_from(
        &self,
        sender: Sender,
        id: &str,
        text: &str,
        pictures: &[String],
    ) -> Result<String, SessionError> {
        let is_blank = text.trim().is_empty();
        if is_blank && pictures.is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        self.refuse_paused_session(id)?;
        let text = if is_blank { "" } else { text }.to_string();
        let given = self.with_attachments(&text, pictures).await?;
        if let Some(queue_id) = self.queue_for_return(id, &text, pictures)? {
            if matches!(sender, Sender::User) {
                self.user_said(id, said_by_user(&text)).await;
            }
            return Ok(queue_id);
        }
        let message = Message {
            given,
            text,
            pictures: pictures.to_vec(),
            sender,
            of_team: None,
        };
        self.ask(id, |reply| Command::Prompt { message, reply })
            .await
    }

    pub(super) async fn prompt_mail(&self, id: &str, mail: Mail) -> Result<(), SessionError> {
        self.give_message(id, Message::mail(mail)).await
    }

    pub(super) async fn give_message(
        &self,
        id: &str,
        message: Message,
    ) -> Result<(), SessionError> {
        self.refuse_paused_session(id)?;
        self.ask(id, |reply| Command::Prompt { message, reply })
            .await
            .map(|_| ())
    }

    pub(super) async fn with_attachments(
        &self,
        text: &str,
        pictures: &[String],
    ) -> Result<Prompt, SessionError> {
        if pictures.is_empty() {
            return Ok(Prompt::from(text));
        }
        let different: HashSet<&String> = pictures.iter().collect();
        if pictures.len() > MAX_PICTURES
            || different.len() < pictures.len()
            || pictures.iter().any(|id| picture_media_type(id).is_none())
        {
            return Err(SessionError::BadPictures);
        }
        let (dir, ids) = (self.data_dir.join(attachments::DIR), pictures.to_vec());
        let read = move || {
            ids.iter()
                .map(|id| attachments::read(&dir, id))
                .collect::<io::Result<Vec<_>>>()
        };
        let read = off_db(read).await?.map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => SessionError::PictureGone,
            _ => SessionError::Internal(format!("reading a picture failed: {e}")),
        })?;
        let (paths, pictures): (Vec<PathBuf>, _) = read.into_iter().unzip();
        Ok(Prompt {
            text: with_pictures(text, &paths),
            pictures,
        })
    }

    pub async fn command(&self, id: &str, cmd: HubCommand) -> Result<String, SessionError> {
        self.refuse_paused_session(id)?;
        self.ask(id, |reply| Command::Run { cmd, reply }).await
    }

    pub async fn context_parts(&self, id: &str) -> Result<Option<ContextParts>, SessionError> {
        self.ask(id, |reply| Command::Context { reply }).await
    }

    pub async fn cancel_queued(&self, id: &str, queue_id: &str) -> Result<(), SessionError> {
        let queue_id = queue_id.to_string();
        self.ask(id, |reply| Command::Cancel { queue_id, reply })
            .await
    }

    pub async fn interrupt(&self, id: &str) -> Result<(), SessionError> {
        self.stop(id, false).await
    }

    pub async fn stop_for_lead(&self, id: &str) -> Result<(), SessionError> {
        self.stop(id, true).await
    }

    async fn stop(&self, id: &str, by_lead: bool) -> Result<(), SessionError> {
        self.ask(id, |reply| Command::Interrupt { by_lead, reply })
            .await
    }

    pub async fn send_now(&self, id: &str) -> Result<(), SessionError> {
        self.ask(id, |reply| Command::SendNow { reply }).await
    }

    pub async fn stop_task(&self, id: &str, task_id: &str) -> Result<(), SessionError> {
        let task_id = task_id.to_string();
        self.ask(id, |reply| Command::StopTask { task_id, reply })
            .await
    }

    pub async fn answer(
        &self,
        id: &str,
        request_id: &str,
        answer: Answer,
    ) -> Result<(), SessionError> {
        let request_id = request_id.to_string();
        self.ask(id, |reply| Command::Answer {
            request_id,
            answer,
            reply,
        })
        .await
    }

    pub async fn reply(&self, id: &str, request_id: &str, text: &str) -> Result<(), SessionError> {
        if text.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        self.refuse_paused_session(id)?;
        let (request_id, text) = (request_id.to_string(), text.to_string());
        self.ask(id, |reply| Command::Reply {
            request_id,
            text,
            reply,
        })
        .await
    }

    pub(super) fn asks_of(&self, id: &str) -> Vec<Ask> {
        match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => handle.asks.clone(),
            _ => Vec::new(),
        }
    }

    pub async fn answer_for_lead(
        &self,
        id: &str,
        request_id: &str,
        given: LeadAnswer,
    ) -> Result<(), SessionError> {
        if let LeadAnswer::Refuse(Some(_)) = given {
            self.refuse_paused_session(id)?;
        }
        let request_id = request_id.to_string();
        self.ask(id, |reply| Command::LeadAnswers {
            request_id,
            given,
            reply,
        })
        .await
    }

    pub async fn hand_to_user(
        &self,
        id: &str,
        request_id: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), SessionError> {
        let request_id = request_id.to_string();
        self.ask(id, |reply| Command::HandToUser {
            request_id,
            by,
            note,
            reply,
        })
        .await
    }

    pub async fn set_model(&self, id: &str, model: &str) -> Result<String, SessionError> {
        let model = model.to_string();
        self.ask(id, |reply| Command::SetModel { model, reply })
            .await
    }

    pub async fn set_mode(&self, id: &str, mode: &str) -> Result<String, SessionError> {
        let mode = mode.to_string();
        self.ask(id, |reply| Command::SetMode { mode, reply }).await
    }

    pub async fn set_effort(&self, id: &str, effort: &str) -> Result<String, SessionError> {
        let effort = effort.to_string();
        self.ask(id, |reply| Command::SetEffort { effort, reply })
            .await
    }

    pub async fn end(&self, id: &str) -> Result<(), SessionError> {
        self.end_as(id, false).await
    }

    pub async fn end_for_lead(&self, id: &str) -> Result<(), SessionError> {
        self.end_as(id, true).await
    }

    async fn end_as(&self, id: &str, by_lead: bool) -> Result<(), SessionError> {
        if self.cancel_return(id, by_lead).await {
            return Ok(());
        }
        if self.settle(id).await.is_some() && self.begin_end_as(id, END_GRACE, by_lead).is_some() {
            return Ok(());
        }
        let key = id.to_string();
        match self.with_db(move |conn| db::find(conn, &key)).await? {
            Some(_) => Ok(()),
            None => Err(SessionError::SessionNotFound),
        }
    }

    pub(super) fn begin_end(&self, id: &str, grace: Duration) -> Option<Handle> {
        self.begin_end_as(id, grace, false)
    }

    fn begin_end_as(&self, id: &str, grace: Duration, by_lead: bool) -> Option<Handle> {
        let mut live = self.live();
        let Some(Entry::Running(handle)) = live.entries.get_mut(id) else {
            return None;
        };
        handle.begin_to_end();
        let _ = handle.commands.send(Command::End { by_lead, grace });
        let handle = (**handle).clone();
        live.publish_waiting();
        Some(handle)
    }

    async fn end_and_wait(&self, id: &str) {
        while self.settle(id).await.is_some() {
            if let Some(handle) = self.begin_end(id, END_GRACE) {
                wait_ended(handle).await;
            }
        }
    }

    pub async fn delete(&self, id: &str) -> Result<(), SessionError> {
        let last = self.last_reports(vec![id.to_string()]).await;
        let leaving = self.delete_untold(id).await?;
        self.tell_leads(leaving, last);
        self.free_workers_of(vec![id.to_string()]);
        Ok(())
    }

    pub(super) fn is_leaving(&self, id: &str, agent_id: &str) -> bool {
        let live = self.live();
        live.deleting.contains_key(id) || live.removing.contains_key(agent_id)
    }

    pub(super) async fn delete_untold(&self, id: &str) -> Result<Vec<Leaving>, SessionError> {
        let _deleting = Mark::new(self, id, |live| &mut live.deleting);
        self.cancel_return(id, false).await;
        self.end_and_wait(id).await;
        let key = id.to_string();
        let leaving = self.with_db(move |conn| db::delete(conn, &key)).await?;
        self.gone(id);
        Ok(leaving)
    }

    pub async fn remove_agent(&self, agent_id: &str) -> Result<(), SessionError> {
        let _removing = Mark::new(self, agent_id, |live| &mut live.removing);
        let key = agent_id.to_string();
        let all = self.with_db(move |conn| db::sessions_of(conn, &key));
        let last = self.last_reports(all.await?).await;
        self.cancel_returns_of(agent_id).await;
        loop {
            let ids: Vec<String> = self
                .live()
                .entries
                .iter()
                .filter(|(_, entry)| match entry {
                    Entry::Starting { agent_id: a, .. } => a == agent_id,
                    Entry::Running(handle) => handle.agent_id == agent_id,
                })
                .map(|(id, _)| id.clone())
                .collect();
            if ids.is_empty() {
                break;
            }
            let ending: Vec<Handle> = ids
                .iter()
                .filter_map(|id| self.begin_end(id, END_GRACE))
                .collect();
            for handle in ending {
                wait_ended(handle).await;
            }
            for id in &ids {
                self.settle(id).await;
            }
        }
        let key = agent_id.to_string();
        let (removed, leaving) = self
            .with_db(move |conn| db::remove_agent(conn, &key))
            .await?;
        for id in &removed {
            self.gone(id);
        }
        self.tell_leads(leaving, last);
        self.free_workers_of(removed);
        Ok(())
    }

    fn gone(&self, id: &str) {
        self.folders.untrack(&Follower::Session(id.to_string()));
        self.forget(id);
    }

    fn forget(&self, id: &str) {
        let mut live = self.live();
        live.ended.remove(id);
        live.counters.remove(id);
        live.mails.remove(id);
        self.publish("session.removed", Some(id), serde_json::json!({}));
        self.quotas.sessions_changed();
    }

    pub async fn resume(
        &self,
        id: &str,
        replaces: Option<&str>,
    ) -> Result<SessionView, SessionError> {
        self.resume_as(id, replaces, Caller::Here)
            .await
            .map(|(view, _)| view)
    }

    pub(crate) async fn resume_as(
        &self,
        id: &str,
        replaces: Option<&str>,
        caller: Caller,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        let this = self.clone();
        let (id, replaces) = (id.to_string(), replaces.map(str::to_string));
        tokio::spawn(async move {
            let resumed = this.resume_now(&id, &caller, WhilePaused::Start).await;
            let runs_at = match &resumed {
                Ok((view, _)) => Some((view.agent_id.clone(), view.cwd.clone())),
                Err(SessionError::StartedElsewhere) => this
                    .place_of(&id)
                    .await
                    .ok()
                    .map(|(agent_id, cwd)| (agent_id, cwd.to_string_lossy().into_owned())),
                Err(_) => None,
            };
            if let (Some(replaces), Some((agent_id, cwd))) = (replaces, runs_at) {
                tokio::spawn(async move {
                    if replaces == id {
                        return;
                    }
                    if let Err(e) = this.replace(&replaces, &agent_id, &cwd).await {
                        this.log
                            .error(&format!("Couldn't remove replaced session {replaces}: {e}"));
                    }
                });
            }
            resumed
        })
        .await
        .map_err(db::internal)?
    }

    async fn replace(&self, id: &str, agent_id: &str, cwd: &str) -> Result<(), SessionError> {
        let _deleting = Mark::new(self, id, |live| &mut live.deleting);
        let key = id.to_string();
        let Some(row) = self
            .with_db(move |conn| db::find_unmarked(conn, &key))
            .await?
        else {
            return Ok(());
        };
        if row.agent_id != agent_id
            || hub_platform::dir_key(Path::new(&row.cwd)) != hub_platform::dir_key(Path::new(cwd))
        {
            return Ok(());
        }
        let Some(handle) = self.settle(id).await else {
            return Ok(());
        };
        let (reply, empty) = oneshot::channel();
        if handle.commands.send(Command::EndIfEmpty { reply }).is_err()
            || !empty.await.unwrap_or(false)
        {
            return Ok(());
        }
        wait_ended(handle).await;
        let last = self.last_reports(vec![id.to_string()]).await;
        let key = id.to_string();
        let deleted = self.with_db(move |conn| db::delete_unmarked(conn, &key));
        if let Some(leaving) = deleted.await? {
            self.gone(id);
            self.tell_leads(leaving, last);
            self.free_workers_of(vec![id.to_string()]);
        }
        Ok(())
    }

    pub(super) async fn resume_now(
        &self,
        id: &str,
        caller: &Caller,
        while_paused: WhilePaused,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        loop {
            if self.live().shutting_down {
                return Err(SessionError::ShuttingDown);
            }
            let key = id.to_string();
            let row = self
                .with_db(move |conn| db::find(conn, &key))
                .await?
                .ok_or(SessionError::SessionNotFound)?;
            {
                if self.is_leaving(id, &row.agent_id) {
                    return Err(SessionError::SessionNotFound);
                }
            }
            if let Some(handle) = self.settle(id).await {
                if handle.ending {
                    wait_ended(handle).await;
                    continue;
                }
                if !handle.owner.is(caller) {
                    return Err(SessionError::StartedElsewhere);
                }
                return Ok((self.view(row).await?, None));
            }
            if while_paused == WhilePaused::Refuse {
                self.refuse_paused(&row.agent_id)?;
            }
            let facts = self.facts_to_start(&row).await?;
            let owner = new_owner(caller);
            let new_launch = owner.launch();
            let Some(guard) = self.register_start(
                id,
                &row.agent_id,
                owner,
                true,
                SessionError::SessionNotFound,
            )?
            else {
                continue;
            };
            let key = id.to_string();
            if self
                .with_db(move |conn| db::find(conn, &key))
                .await?
                .is_none()
            {
                return Err(SessionError::SessionNotFound);
            }
            let resume = Some(row.agent_session_id.clone());
            let again = self.start_again(&guard, row, facts, resume).await?;
            return Ok((self.run_again(guard, again), new_launch));
        }
    }

    pub(super) async fn facts_to_start(&self, row: &db::Row) -> Result<Facts, SessionError> {
        let facts = self.facts_of(row).await?;
        if facts.status != hub_agent_base::Status::Ok {
            return Err(SessionError::AgentUnavailable(
                facts.hint.clone().unwrap_or_default(),
            ));
        }
        if !facts.cwd_ok {
            return Err(SessionError::ResumeCwdNotFound(row.cwd.clone()));
        }
        Ok(facts)
    }

    pub(super) async fn start_again(
        &self,
        guard: &StartGuard<'_>,
        row: db::Row,
        facts: Facts,
        resume: Option<String>,
    ) -> Result<StartedAgain, SessionError> {
        let env = self.env()?;
        let cwd = PathBuf::from(&row.cwd);
        let launch = self
            .prepare_launch(
                guard,
                &row.agent_id,
                &row.kind,
                &cwd,
                row.schedule.is_some(),
            )
            .await;
        let spec = StartSpec {
            cwd,
            resume,
            agent_mcp: agent_mcp_spec(launch.as_ref()),
            plugins: None,
            variables: Variables::default(),
        };
        let mut started = self
            .start_live(env, &row.agent_id, &row.kind, row.dir.as_deref(), spec)
            .await?;
        if let Err(e) = self.still_wanted(&row.agent_id, SessionError::AgentNotFound) {
            started.live.kill();
            return Err(e);
        }
        Ok(StartedAgain {
            row,
            facts,
            started,
            launch,
        })
    }

    pub(super) async fn start_over(
        &self,
        guard: &StartGuard<'_>,
        row: db::Row,
        facts: Facts,
    ) -> Result<StartedAgain, SessionError> {
        let id = row.id.clone();
        let mut again = self.start_again(guard, row, facts, None).await?;
        let agent_session_id = again.started.live.agent_session_id().to_string();
        let noted = self
            .with_db(move |conn| db::set_agent_session(conn, &id, &agent_session_id))
            .await;
        match noted {
            Ok(row) => Ok(StartedAgain { row, ..again }),
            Err(e) => {
                again.started.live.kill();
                Err(e)
            }
        }
    }

    pub(super) fn run_again(&self, guard: StartGuard<'_>, again: StartedAgain) -> SessionView {
        let StartedAgain {
            row,
            facts,
            started,
            launch,
        } = again;
        let follower = Follower::Session(row.id.clone());
        self.folders.track(&follower, Path::new(&row.cwd));
        let view = row.view(self.state_of(&row.id), &facts);
        self.run_actor(
            guard,
            &row.agent_id,
            started,
            launch,
            "session.updated",
            &view,
        );
        view
    }

    async fn prepare_launch(
        &self,
        guard: &StartGuard<'_>,
        agent: &str,
        kind: &str,
        cwd: &Path,
        opened_by_schedule: bool,
    ) -> Option<LaunchTicket> {
        let agent_mcp = self.agent_mcp.as_ref()?;
        let of_kind = || self.kinds.find(kind)?.tool_wait();
        let tool_wait = self.tool_wait.or_else(of_kind);
        let asker = Asker {
            session: guard.id.clone(),
            agent: agent.to_string(),
            kind: kind.to_string(),
            cwd: cwd.to_path_buf(),
        };
        let from = guard.owner.tools();
        let ticket = agent_mcp.prepare_launch(asker, tool_wait, from, opened_by_schedule);
        Some(ticket.await)
    }

    fn still_wanted(&self, agent_id: &str, removing: SessionError) -> Result<(), SessionError> {
        let live = self.live();
        if live.shutting_down {
            Err(SessionError::ShuttingDown)
        } else if live.removing.contains_key(agent_id) {
            Err(removing)
        } else {
            Ok(())
        }
    }

    pub async fn shutdown(&self, reason: Option<StopReason>) {
        let limit = Instant::now() + SHUTDOWN_LIMIT;
        self.quotas.shutdown();
        self.begin_shutdown(reason, limit);
        self.stopping.send_replace(true);
        if reason.is_some() {
            self.write_returns().await;
        }
        let left = limit.saturating_duration_since(Instant::now());
        let grace = SHUTDOWN_GRACE.min(left.saturating_sub(KILL_BEFORE_LIMIT));
        let all_ended = async {
            loop {
                let ids: Vec<String> = self.live().entries.keys().cloned().collect();
                if ids.is_empty() {
                    return;
                }
                let ending: Vec<Handle> = ids
                    .iter()
                    .filter_map(|id| self.begin_end(id, grace))
                    .collect();
                for handle in ending {
                    wait_ended(handle).await;
                }
                for id in &ids {
                    self.settle(id).await;
                }
            }
        };
        let _ = tokio::time::timeout_at(limit, all_ended).await;
        let _ = tokio::time::timeout_at(limit, self.list_is_up_to_date()).await;
    }
}

pub(super) async fn wait_ended(handle: Handle) {
    let mut ended = handle.ended;
    let _ = ended.changed().await;
}

struct Mark<'a> {
    sessions: &'a Sessions,
    key: String,
    set: fn(&mut Live) -> &mut HashMap<String, usize>,
}

impl<'a> Mark<'a> {
    fn new(
        sessions: &'a Sessions,
        key: &str,
        set: fn(&mut Live) -> &mut HashMap<String, usize>,
    ) -> Self {
        *set(&mut sessions.live())
            .entry(key.to_string())
            .or_default() += 1;
        Mark {
            sessions,
            key: key.to_string(),
            set,
        }
    }
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        let mut live = self.sessions.live();
        let marks = (self.set)(&mut live);
        if let Some(count) = marks.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                marks.remove(&self.key);
            }
        }
    }
}

fn agent_mcp_spec(launch: Option<&LaunchTicket>) -> Option<AgentMcpSpec> {
    let ticket = launch.filter(|ticket| !ticket.tools.is_empty())?;
    Some(AgentMcpSpec {
        mcp_url: ticket.mcp_url.clone(),
        key: ticket.key.clone(),
        guide_text: ticket.guide_text.clone(),
        guide_file: ticket.guide_file.clone(),
        extra_dirs: ticket.extra_dirs.clone(),
        auto_allow: ticket.auto_allow.clone(),
        allow_all: ticket.auto_allow.len() == ticket.tools.len(),
    })
}
