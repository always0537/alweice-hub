//! Live sessions (DESIGN-05 C4): which sessions run in this run of the core, and the commands
//! they take. Each running session has an actor (see `actor.rs`) that owns its CLI; everything
//! here only finds the actor, or starts one, and hands it commands. What runs is known only in
//! memory: after a restart every session is ended.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use hub_agent_base::AgentEnv;
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, BackgroundItem, DriverError, ExistingSession, HubCommand,
    LiveSession, MAX_PICTURES, Mail, PluginSwitches, Prompt, StartSpec, UNSUPPORTED, Variables,
    picture_media_type, title_without_attachments, with_pictures,
};
use hub_base::caller::{Owner, new_owner};
use hub_base::still_working::StillWorking;
use hub_base::tool::Asker;
use hub_folders::Follower;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::actor::asks::{Ask, HandedBy};
use super::actor::lead_answers::LeadAnswer;
use super::actor::{self, Command, Message, Sender, Snapshot};
use super::stopping::{Names, Stopping};
use super::team_mail::Followed;
use super::teams::TeamMember;
use super::{
    Caller, DRIVER_TIMEOUT, Launch, SessionError, SessionState, SessionView, Sessions,
    TIMEOUT_REASON, db, driver_reason, off_db,
};
use crate::agent_mcp::LaunchTicket;
use crate::attachments;
use crate::variables::Values;

#[cfg(test)]
pub(crate) mod tests;

/// How many characters of the first line make a new session's title (DESIGN-04 K42).
const TITLE_CHARS: usize = 80;

/// How long an ended session's CLI has to end by itself before it is killed (decision 15, K110).
pub(super) const END_GRACE: Duration = Duration::from_secs(10);

/// How long the CLIs have to end by themselves when the core stops (decision 14).
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

/// How long stopping the sessions may take in all (below systemd's 5 seconds, DESIGN-05 D7).
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(4);

/// What only this run of the core knows about the sessions.
#[derive(Default)]
pub(super) struct Live {
    /// The sessions starting or running, by the Hub's id.
    pub entries: HashMap<String, Entry>,
    /// How each session that ran in this run ended.
    pub ended: HashMap<String, EndedInfo>,
    /// The numbers each session keeps across its starts in this run.
    pub counters: HashMap<String, Counters>,
    pub mails: HashMap<String, HashMap<String, Followed>>,
    /// The agents being removed: their sessions are ended and no new one starts (K36).
    pub removing: HashMap<String, usize>,
    /// The sessions being deleted or replaced: they are not resumed (K36).
    pub deleting: HashMap<String, usize>,
    /// The core is stopping: nothing starts any more.
    pub shutting_down: bool,
    pub asked_to_stop: bool,
    pub waiting: watch::Sender<Vec<StillWorking>>,
}

/// A session that starts or runs.
pub(super) enum Entry {
    /// Its CLI is being started. The starter holds the sender and drops it once the entry is
    /// replaced or removed; waiters wait for that.
    Starting {
        agent_id: String,
        owner: Owner,
        done: watch::Receiver<()>,
    },
    Running(Handle),
}

/// How to reach a running session's actor.
#[derive(Clone)]
pub(super) struct Handle {
    pub agent_id: String,
    /// Whose it is; changed by the actor (`TakeOver`).
    pub owner: Owner,
    pub commands: mpsc::UnboundedSender<Command>,
    /// `Running` or `Waiting`; set by the actor.
    pub state: SessionState,
    /// Whether a turn runs; set by the actor.
    pub turn_running: bool,
    /// The work running in the background; set by the actor.
    pub background: Vec<BackgroundItem>,
    pub asks: Vec<Ask>,
    pub compacting: bool,
    pub has_unread: bool,
    pub names: Names,
    pub stopping: Stopping,
    /// Asked to end: set by `begin_end` (End, delete, removing its agent, shutdown), and by the
    /// actor when it ends an empty session (`EndIfEmpty`).
    pub ending: bool,
    /// The project's plugins it was started with, and whether each is on.
    pub switches: BTreeMap<String, bool>,
    /// The actor holds the sender; it is dropped once the actor is done.
    pub ended: watch::Receiver<()>,
}

impl Handle {
    fn works(&self) -> bool {
        self.turn_running || !self.background.is_empty()
    }
}

pub(super) struct Started {
    pub live: Box<dyn LiveSession>,
    /// A moment just before the start: the CLI may have read its account at any time after it.
    pub at: Instant,
    /// As [`Handle::switches`].
    pub switches: BTreeMap<String, bool>,
}

/// What a resume does with an ended session whose agent's work is held back (PRD-58). A user may
/// open one to read it; nothing else may wake it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhilePaused {
    Start,
    Refuse,
}

/// Who ended a session (K106; never shown).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndedBy {
    User,
    Agent,
}

/// How a session ended in this run.
#[derive(Debug, Clone)]
pub(super) struct EndedInfo {
    pub by: EndedBy,
    /// Only when the agent's CLI ended by itself with a reason (K35).
    pub exit_reason: Option<String>,
}

/// What a session counts across its starts in this run.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Counters {
    /// How many times it was started (the `g<n>-` of its request ids, K105).
    pub generation: u32,
    /// The number of its last prompt (`p<n>`).
    pub prompts: u64,
}

pub(super) struct Opening<'a> {
    pub id: String,
    pub agent_id: &'a str,
    pub cwd: &'a str,
    pub title: String,
    pub title_by_user: bool,
    pub lead: Option<TeamMember>,
    pub has_prompt: bool,
}

/// Removes a `Starting` entry unless it became running; dropping it wakes the waiters.
pub(super) struct StartGuard<'a> {
    sessions: &'a Sessions,
    id: String,
    owner: Owner,
    armed: bool,
    _done: watch::Sender<()>,
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut live = self.sessions.live();
            if let Some(Entry::Starting { .. }) = live.entries.get(&self.id) {
                live.entries.remove(&self.id);
            }
        }
    }
}

/// The first line of a prompt (without a final `\r`), cut to [`TITLE_CHARS`] characters, with
/// no ellipsis; of the lines of files after it only a name, when there is nothing else.
pub(super) fn title_of(text: &str) -> String {
    let typed = title_without_attachments(text);
    // Looks like a line cut off, which only what an agent gives can be.
    let text = if typed.is_empty() { text } else { &typed };
    let line = text.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.chars().take(TITLE_CHARS).collect()
}

impl Sessions {
    pub(super) fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether the session runs, whether a turn of it runs, the work running in its background,
    /// why it ended when its CLI ended by itself, and whose it is (`SessionView::owner`).
    pub(super) fn state_of(
        &self,
        id: &str,
    ) -> (
        SessionState,
        bool,
        Vec<BackgroundItem>,
        Option<String>,
        Option<String>,
    ) {
        let live = self.live();
        match live.entries.get(id) {
            Some(Entry::Running(handle)) => (
                handle.state,
                handle.turn_running,
                handle.background.clone(),
                None,
                Some(handle.owner.label()),
            ),
            Some(Entry::Starting { owner, .. }) => (
                SessionState::Running,
                false,
                Vec::new(),
                None,
                Some(owner.label()),
            ),
            None => (
                SessionState::Ended,
                false,
                Vec::new(),
                live.ended
                    .get(id)
                    .filter(|e| e.by == EndedBy::Agent)
                    .and_then(|e| e.exit_reason.clone()),
                None,
            ),
        }
    }

    /// Whether a turn of one of the agent's sessions runs now (for the quota service).
    // Used by PRD17-S3b's rules.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn turn_running(&self, agent_id: &str) -> bool {
        self.live().entries.values().any(|entry| match entry {
            Entry::Running(handle) => handle.agent_id == agent_id && handle.turn_running,
            Entry::Starting { .. } => false,
        })
    }

    /// Whether one of the agent's sessions works now: a turn, or something in its background.
    pub(crate) fn working(&self, agent_id: &str) -> bool {
        self.live().entries.values().any(|entry| match entry {
            Entry::Running(handle) => handle.agent_id == agent_id && handle.works(),
            Entry::Starting { .. } => false,
        })
    }

    /// Ends every session of the agent that works, each with `reason` as why (PRD-58); how many.
    /// The CLI itself is ended, not only its turn: work in its background would go on, and start
    /// turns when it is done. Idle sessions stay.
    pub(crate) fn stop_work(&self, agent_id: &str, reason: &'static str) -> usize {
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
                let _ = handle
                    .commands
                    .send(Command::StopForQuota { reason, grace });
                stopped += 1;
            }
        }
        live.publish_waiting();
        stopped
    }

    /// An error while the agent's work is held back (PRD-58).
    pub(super) fn refuse_paused(&self, agent_id: &str) -> Result<(), SessionError> {
        match self.quotas.paused(agent_id) {
            Some(_) => Err(SessionError::QuotaPaused),
            None => Ok(()),
        }
    }

    /// [`Sessions::refuse_paused`] of session `id`'s agent, when it runs.
    fn refuse_paused_session(&self, id: &str) -> Result<(), SessionError> {
        let agent_id = match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => handle.agent_id.clone(),
            Some(Entry::Starting { agent_id, .. }) => agent_id.clone(),
            None => return Ok(()),
        };
        self.refuse_paused(&agent_id)
    }

    /// The running session's handle once any start in progress is over; `None` when it does
    /// not run (K23).
    pub(super) async fn settle(&self, id: &str) -> Option<Handle> {
        loop {
            let mut done = match self.live().entries.get(id) {
                None => return None,
                Some(Entry::Running(handle)) => return Some(handle.clone()),
                Some(Entry::Starting { done, .. }) => done.clone(),
            };
            // Only ever ends by the sender being dropped.
            let _ = done.changed().await;
        }
    }

    /// Registers a session as starting for `owner` (one more start for its generation); `None` when
    /// it already starts or runs. While its agent is being removed it is `removing` (K36); while it
    /// is being deleted, `SessionNotFound`.
    pub(super) fn register_start(
        &self,
        id: &str,
        agent_id: &str,
        owner: Owner,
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
                done: receiver,
            },
        );
        live.counters.entry(id.to_string()).or_default().generation += 1;
        Ok(Some(StartGuard {
            sessions: self,
            id: id.to_string(),
            owner,
            armed: true,
            _done: sender,
        }))
    }

    /// Starts the agent's CLI with the plugins of the project it starts in and the agent's
    /// variables, which are put in `spec` here. Given up after [`DRIVER_TIMEOUT`] or when the core
    /// stops (the future is dropped, and with it the CLI, K112).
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
        let at = Instant::now();
        let start = async {
            let plugins = self.plugins_for(agent_id, &spec.cwd).await?;
            let switches = plugins.as_ref().map(|plugins| plugins.switches.clone());
            let variables = self.variables_for(agent_id).await?;
            let spec = StartSpec {
                plugins,
                variables,
                ..spec
            };
            let live = driver.start(ctx, spec).await?;
            Ok::<_, DriverError>(Started {
                live,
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
            // The core stops: the start is dropped, and with it the CLI (K24).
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

    /// The agent's variables as they are now: a change is there at the next start.
    async fn variables_for(&self, agent_id: &str) -> Result<Variables, DriverError> {
        let values = self.db.call(|conn| Values::read(conn)).await;
        Ok(values.map_err(DriverError::Variables)?.of(agent_id))
    }

    /// The project's plugins the running session `id` was started with; `None` when it does not
    /// run (or starts).
    pub fn switches_of(&self, id: &str) -> Option<BTreeMap<String, bool>> {
        match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => Some(handle.switches.clone()),
            _ => None,
        }
    }

    /// Turns a starting session into a running one under the lock, sends `kind` with `view`
    /// (before the actor sends anything), and starts its actor, which keeps `launch` until its
    /// agent ends.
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
                Entry::Running(Handle {
                    agent_id: agent_id.to_string(),
                    owner: guard.owner.clone(),
                    commands: commands.clone(),
                    state: SessionState::Running,
                    turn_running: false,
                    background: Vec::new(),
                    asks: Vec::new(),
                    compacting: false,
                    has_unread: false,
                    names: Names {
                        title: view.title.clone(),
                        agent: view.agent_name.clone(),
                    },
                    stopping: Stopping::default(),
                    ending: false,
                    switches: started.switches,
                    ended: ended_rx,
                }),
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
            started.at,
            launch,
            receiver,
            ended_tx,
            counters,
        );
        tokio::spawn(actor.run());
        commands
    }

    /// Starts a new session in `cwd` and sends it `text` (K22, K114); an empty `text` only
    /// starts it, and the first prompt sent later titles it. The session is this Hub's own.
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

    /// [`Sessions::create`] for `caller`, whose the session is, with the launch it gets. Run in
    /// its own task, so a caller that goes away does not leave half a session.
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
            .register_start(&id, &agent.id, owner, SessionError::AgentNotFound)?
            .ok_or_else(|| SessionError::Internal("a new session id is taken".to_string()))?;
        // Dropped on every way out before the actor holds it, which revokes its key.
        let launch = self
            .prepare_launch(&guard, &agent.id, &agent.kind, &folder)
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
        // Its agent may have started being removed meanwhile (K126), or the core stopping.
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
        // Before the actor runs: a turn's windows it sends must find the agent tracked.
        self.quotas.sessions_changed();
        let facts = self.facts_of(&row).await?;
        let owner = Some(guard.owner.label());
        let view = row.view(
            SessionState::Running,
            false,
            Vec::new(),
            None,
            owner,
            &facts,
        );
        let commands = self.run_actor(guard, &agent.id, started, launch, "session.added", &view);
        // After `session.added`: its folder's first `session.patch` must not come before it.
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
            has_prompt,
        };
        let (view, commands) = self.open_new(opening, owner).await?;
        if !has_prompt {
            return Ok(view);
        }
        // The first prompt goes through the actor as any other; its result is the actor's.
        let (reply, answer) = oneshot::channel();
        let message = Message {
            text: text.to_string(),
            pictures: Vec::new(),
            sender: Sender::User,
            given: Prompt::from(text),
            of_team: None,
        };
        let prompt = Command::Prompt { message, reply };
        // A refused prompt is dropped by the actor (`session.prompt_dropped`); the session itself
        // was created all the same.
        if commands.send(prompt).is_ok()
            && let Ok(Err(e)) = answer.await
        {
            self.log
                .error(&format!("Session {}: first prompt not sent: {e}", view.id));
        }
        Ok(view)
    }

    /// Sends a command to the session's actor, once its start is over, and waits for the
    /// answer. A session that does not run is ended (or not found).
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

    /// The agent's sessions in `cwd`, asked of the running session `id`; `None` when it gives no
    /// list, or does not run with agent `agent_id` in that folder. One that is only starting is
    /// not waited for.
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
        // A session that ends meanwhile drops the reply.
        answer.await.ok()?
    }

    /// Makes a running session `caller`'s and sends `session.updated`; answers the session with
    /// the launch the caller gets. One that is the caller's already is answered as it is.
    pub(crate) async fn take_over(
        &self,
        id: &str,
        caller: Caller,
    ) -> Result<(SessionView, Option<Launch>), SessionError> {
        self.ask(id, |reply| Command::TakeOver { caller, reply })
            .await
    }

    /// Sends `session.updated` with `view`. A take-over may have come since the view was made: the
    /// owner is read again under the lock the event goes out under, so no event with the one
    /// before follows the take-over's.
    pub(super) fn publish_updated(&self, view: &mut SessionView) {
        let mut live = self.live();
        if view.state != SessionState::Ended
            && let Some(Entry::Running(handle)) = live.entries.get_mut(&view.id)
        {
            view.owner = Some(handle.owner.label());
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

    /// A running session's content as its actor holds it; `None` when it does not run.
    pub(super) async fn live_items(&self, id: &str) -> Option<Snapshot> {
        let handle = self.settle(id).await?;
        let (reply, answer) = oneshot::channel();
        handle.commands.send(Command::Items { reply }).ok()?;
        answer.await.ok()
    }
}

impl Sessions {
    /// Hands a prompt to a running session's agent, as typed, with the `pictures` of these ids,
    /// also while a turn runs; answers its queue id (`p<n>`), without waiting for the agent to
    /// read it. With pictures the text may be empty.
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
        // Blank text beside pictures would show as an empty message.
        let text = if is_blank { "" } else { text }.to_string();
        let message = Message {
            given: self.with_attachments(&text, pictures).await?,
            text,
            pictures: pictures.to_vec(),
            sender,
            of_team: None,
        };
        self.ask(id, |reply| Command::Prompt { message, reply })
            .await
    }

    /// Hands a mail to a running session's agent.
    pub(super) async fn prompt_mail(&self, id: &str, mail: Mail) -> Result<(), SessionError> {
        self.refuse_paused_session(id)?;
        let message = Message::mail(mail);
        self.ask(id, |reply| Command::Prompt { message, reply })
            .await
            .map(|_| ())
    }

    /// `text` as the agent gets it, with the `pictures` of these ids.
    async fn with_attachments(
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
        let (dir, ids) = (self.attachments.clone(), pictures.to_vec());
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

    /// Queues a Hub command in a running session (PRD-21, ADR-21-1); answers its queue id
    /// (`p<n>`). Run with the agent's `run_command` once no turn runs and no prompt is unread;
    /// an `exclusive` one already queued or running is `CommandPending`.
    pub async fn command(&self, id: &str, cmd: HubCommand) -> Result<String, SessionError> {
        self.refuse_paused_session(id)?;
        self.ask(id, |reply| Command::Run { cmd, reply }).await
    }

    /// Takes a queued Hub command off a running session's queue, by its queue id: only one
    /// whose spec is `cancellable` (`NotCancellable` otherwise, a prompt included); not in the
    /// queue (sent, dropped, never there) is `NotQueued`.
    pub async fn cancel_queued(&self, id: &str, queue_id: &str) -> Result<(), SessionError> {
        let queue_id = queue_id.to_string();
        self.ask(id, |reply| Command::Cancel { queue_id, reply })
            .await
    }

    /// Stops the running turn, with the prompts the agent has not read and the queued commands;
    /// answers once the agent did (decision 17, K128). Nothing to stop is `Ok` at once.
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

    /// Makes the agent read every unread prompt at once (PRD-49); answers once it has, within 10
    /// seconds. Nothing unread is `Ok` at once.
    pub async fn send_now(&self, id: &str) -> Result<(), SessionError> {
        self.ask(id, |reply| Command::SendNow { reply }).await
    }

    /// Stops one piece of background work by its id (PRD-20 I3): work no longer listed is `Ok`
    /// at once, work that cannot be stopped is `TaskNotStoppable`; otherwise answers once the
    /// agent took it, within 8 seconds.
    pub async fn stop_task(&self, id: &str, task_id: &str) -> Result<(), SessionError> {
        let task_id = task_id.to_string();
        self.ask(id, |reply| Command::StopTask { task_id, reply })
            .await
    }

    /// Answers a request of the agent; `request_id` is the one the API shows (K21, K105).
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

    /// Answers a request of the agent with a message, as typed: the agent gets it as a prompt, then
    /// the request is refused.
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

    /// Switches the model; answers it once the agent did, within 8 seconds (K104).
    pub async fn set_model(&self, id: &str, model: &str) -> Result<String, SessionError> {
        let model = model.to_string();
        self.ask(id, |reply| Command::SetModel { model, reply })
            .await
    }

    /// Switches the mode; answers it once the agent did, within 8 seconds (K104).
    pub async fn set_mode(&self, id: &str, mode: &str) -> Result<String, SessionError> {
        let mode = mode.to_string();
        self.ask(id, |reply| Command::SetMode { mode, reply }).await
    }

    /// Switches the effort; answers it once the agent did, within 8 seconds.
    pub async fn set_effort(&self, id: &str, effort: &str) -> Result<String, SessionError> {
        let effort = effort.to_string();
        self.ask(id, |reply| Command::SetEffort { effort, reply })
            .await
    }

    /// Ends a running session (decision 15): its CLI is asked to end and killed after
    /// [`END_GRACE`]; answers at once, without waiting for that. A session that does not run
    /// is `Ok` too.
    pub async fn end(&self, id: &str) -> Result<(), SessionError> {
        self.end_as(id, false).await
    }

    pub async fn end_for_lead(&self, id: &str) -> Result<(), SessionError> {
        self.end_as(id, true).await
    }

    async fn end_as(&self, id: &str, by_lead: bool) -> Result<(), SessionError> {
        if self.settle(id).await.is_some() && self.begin_end_as(id, END_GRACE, by_lead).is_some() {
            return Ok(());
        }
        let key = id.to_string();
        match self.with_db(move |conn| db::find(conn, &key)).await? {
            Some(_) => Ok(()),
            None => Err(SessionError::SessionNotFound),
        }
    }

    /// Marks a running session as ending and asks its actor to end it; `None` when it does not
    /// run (or starts).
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
        let handle = handle.clone();
        live.publish_waiting();
        Some(handle)
    }

    /// Ends the session when it runs (once its start is over) and waits until it has ended.
    async fn end_and_wait(&self, id: &str) {
        while self.settle(id).await.is_some() {
            if let Some(handle) = self.begin_end(id, END_GRACE) {
                wait_ended(handle).await;
            }
        }
    }

    /// Takes a session off the list (decision 12): a running (or starting) one is ended first;
    /// the agent's own record is not touched. Sends `session.removed`.
    pub async fn delete(&self, id: &str) -> Result<(), SessionError> {
        let _deleting = Mark::new(self, id, |live| &mut live.deleting);
        self.end_and_wait(id).await;
        let key = id.to_string();
        self.with_db(move |conn| db::delete(conn, &key)).await?;
        self.gone(id);
        Ok(())
    }

    /// Removes an agent with its sessions in the list (decision 8): its running (and starting)
    /// sessions are ended first, and none starts meanwhile (K36). Nothing in the agent's
    /// folder is touched. Sends `session.removed` for each session.
    pub async fn remove_agent(&self, agent_id: &str) -> Result<(), SessionError> {
        let _removing = Mark::new(self, agent_id, |live| &mut live.removing);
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
            // The starting ones: they end up running (ended in the next round) or gone.
            for id in &ids {
                self.settle(id).await;
            }
        }
        let key = agent_id.to_string();
        let removed = self
            .with_db(move |conn| db::remove_agent(conn, &key))
            .await?;
        for id in &removed {
            self.gone(id);
        }
        Ok(())
    }

    /// What follows once a session's row is deleted.
    fn gone(&self, id: &str) {
        self.folders.untrack(&Follower::Session(id.to_string()));
        self.forget(id);
    }

    /// Forgets a session taken off the list, and says so.
    fn forget(&self, id: &str) {
        let mut live = self.live();
        live.ended.remove(id);
        live.counters.remove(id);
        live.mails.remove(id);
        self.publish("session.removed", Some(id), serde_json::json!({}));
        self.quotas.sessions_changed();
    }

    /// Goes on with an ended session (acceptance 8): its CLI is started again with the agent's
    /// id, and its history comes first. A session that runs (or starts) is answered as it is,
    /// without a second CLI; one that is ending is resumed once it has ended (K36).
    ///
    /// Once it runs, the session `replaces` is taken off the list if it is still empty (see
    /// [`Sessions::replace`]). That is not waited for, and goes on when the caller goes away; a
    /// resume that failed replaces nothing. The session is this Hub's own.
    pub async fn resume(
        &self,
        id: &str,
        replaces: Option<&str>,
    ) -> Result<SessionView, SessionError> {
        self.resume_as(id, replaces, Caller::Here)
            .await
            .map(|(view, _)| view)
    }

    /// [`Sessions::resume`] for `caller`, whose the session is once it was started, with the
    /// launch it gets. One that runs already and is not the caller's is `StartedElsewhere`; it
    /// runs all the same, so `replaces` is taken off the list then too.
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

    /// Ends session `id` and takes it off the list, when it runs with agent `agent_id` in `cwd`,
    /// the user neither named nor pinned it, and it was opened new with nothing said in it.
    /// Anything else is left as it is.
    async fn replace(&self, id: &str, agent_id: &str, cwd: &str) -> Result<(), SessionError> {
        // Held to the end: nobody resumes the session between its end and its removal.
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
        // A session that ends meanwhile drops the command or its reply.
        if handle.commands.send(Command::EndIfEmpty { reply }).is_err()
            || !empty.await.unwrap_or(false)
        {
            return Ok(());
        }
        wait_ended(handle).await;
        // The user may have named or pinned it while it ended: `delete_unmarked` checks again.
        let key = id.to_string();
        if self
            .with_db(move |conn| db::delete_unmarked(conn, &key))
            .await?
        {
            self.gone(id);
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
                let live = self.live();
                if live.deleting.contains_key(id) || live.removing.contains_key(&row.agent_id) {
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
            let env = self.env()?;
            let facts = self.facts_of(&row).await?;
            if facts.status != hub_agent_base::Status::Ok {
                return Err(SessionError::AgentUnavailable(
                    facts.hint.clone().unwrap_or_default(),
                ));
            }
            if !facts.cwd_ok {
                return Err(SessionError::ResumeCwdNotFound(row.cwd.clone()));
            }
            let owner = new_owner(caller);
            let new_launch = owner.launch();
            let Some(guard) =
                self.register_start(id, &row.agent_id, owner, SessionError::SessionNotFound)?
            else {
                // Another start or a run got there first: answer that one.
                continue;
            };
            // A delete or an agent removal may have finished since the row was read; one that
            // starts from now on waits for this start (K36).
            let key = id.to_string();
            if self
                .with_db(move |conn| db::find(conn, &key))
                .await?
                .is_none()
            {
                return Err(SessionError::SessionNotFound);
            }
            // Only now that this start holds the guard: a new key revokes the session's last one.
            let cwd = PathBuf::from(&row.cwd);
            let launch = self
                .prepare_launch(&guard, &row.agent_id, &row.kind, &cwd)
                .await;
            let spec = StartSpec {
                cwd,
                resume: Some(row.agent_session_id.clone()),
                agent_mcp: agent_mcp_spec(launch.as_ref()),
                plugins: None,
                variables: Variables::default(),
            };
            let mut started = self
                .start_live(env, &row.agent_id, &row.kind, row.dir.as_deref(), spec)
                .await?;
            // Its agent may have started being removed meanwhile (K126), or the core stopping.
            if let Err(e) = self.still_wanted(&row.agent_id, SessionError::AgentNotFound) {
                started.live.kill();
                return Err(e);
            }
            let follower = Follower::Session(row.id.clone());
            self.folders.track(&follower, Path::new(&row.cwd));
            let view = row.view(
                SessionState::Running,
                false,
                Vec::new(),
                None,
                Some(guard.owner.label()),
                &facts,
            );
            self.run_actor(
                guard,
                &row.agent_id,
                started,
                launch,
                "session.updated",
                &view,
            );
            return Ok((view, new_launch));
        }
    }

    /// The launch ticket of the session `guard` starts for the agent `agent`, which is of `kind`,
    /// working in `cwd` (PRD-24 I6): a new key, which revokes the session's last one, and the guide written. `None` without the agent MCP endpoint.
    async fn prepare_launch(
        &self,
        guard: &StartGuard<'_>,
        agent: &str,
        kind: &str,
        cwd: &Path,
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
        Some(agent_mcp.prepare_launch(asker, tool_wait, from).await)
    }

    /// After a start: an error when its agent is being removed (`removing`) or the core stops.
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

    /// Ends every session when the core stops (decisions 2, 14, 15; K24): nothing starts any
    /// more, the starts in progress are dropped, and every running CLI is asked to end and
    /// killed after 3 seconds. Returns within 4 seconds.
    pub async fn shutdown(&self) {
        self.quotas.shutdown();
        self.live().shutting_down = true;
        self.stopping.send_replace(true);
        let all_ended = async {
            loop {
                let ids: Vec<String> = self.live().entries.keys().cloned().collect();
                if ids.is_empty() {
                    return;
                }
                let ending: Vec<Handle> = ids
                    .iter()
                    .filter_map(|id| self.begin_end(id, SHUTDOWN_GRACE))
                    .collect();
                for handle in ending {
                    wait_ended(handle).await;
                }
                for id in &ids {
                    self.settle(id).await;
                }
            }
        };
        let _ = tokio::time::timeout(SHUTDOWN_LIMIT, all_ended).await;
    }
}

/// Waits until the actor behind `handle` is done.
pub(super) async fn wait_ended(handle: Handle) {
    let mut ended = handle.ended;
    // Only ever ends by the sender being dropped.
    let _ = ended.changed().await;
}

/// An id counted in one of the marks of [`Live`] for as long as it is held (several deletes of
/// one session may run at once).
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

/// What the agent is given of `launch`: `None` without a ticket, or when it mounts no tool (the
/// agent starts as before).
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
