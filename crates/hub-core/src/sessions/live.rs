//! Live sessions (DESIGN-05 C4): which sessions run in this run of the core, and the commands
//! they take. Each running session has an actor (see `actor.rs`) that owns its CLI; everything
//! here only finds the actor, or starts one, and hands it commands. What runs is known only in
//! memory: after a restart every session is ended.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use hub_agent::AgentEnv;
use hub_agent::session::{AgentCtx, Answer, LiveSession, StartSpec, UNSUPPORTED};
use tokio::sync::{mpsc, oneshot, watch};

use super::actor::{self, Command, Snapshot};
use super::{
    DRIVER_TIMEOUT, SessionError, SessionState, SessionView, Sessions, TIMEOUT_REASON, db,
    driver_reason,
};

#[cfg(test)]
pub(super) mod tests;

/// How many characters of the first line make a new session's title (DESIGN-04 K42).
const TITLE_CHARS: usize = 80;

/// What only this run of the core knows about the sessions.
#[derive(Default)]
pub(super) struct Live {
    /// The sessions starting or running, by the Hub's id.
    pub entries: HashMap<String, Entry>,
    /// How each session that ran in this run ended.
    pub ended: HashMap<String, EndedInfo>,
    /// The numbers each session keeps across its starts in this run.
    pub counters: HashMap<String, Counters>,
}

/// A session that starts or runs.
pub(super) enum Entry {
    /// Its CLI is being started. The starter holds the sender and drops it once the entry is
    /// replaced or removed; waiters wait for that.
    Starting {
        #[allow(dead_code)] // Read once agents can be removed with their live sessions.
        agent_id: String,
        done: watch::Receiver<()>,
    },
    Running(Handle),
}

/// How to reach a running session's actor.
#[derive(Clone)]
#[allow(dead_code)] // `agent_id`, `ending` and `ended` are read once sessions can be ended.
pub(super) struct Handle {
    pub agent_id: String,
    pub commands: mpsc::UnboundedSender<Command>,
    /// `Running` or `Waiting`; set by the actor.
    pub state: SessionState,
    /// Asked to end (End, delete, removing its agent, shutdown).
    pub ending: bool,
    /// The actor holds the sender; it is dropped once the actor is done.
    pub ended: watch::Receiver<()>,
}

/// Who ended a session (K106; never shown).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndedBy {
    #[allow(dead_code)] // Set once sessions can be ended.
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

/// Removes a `Starting` entry unless it became running; dropping it wakes the waiters.
pub(super) struct StartGuard<'a> {
    sessions: &'a Sessions,
    id: String,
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
/// no ellipsis.
pub(super) fn title_of(text: &str) -> String {
    let line = text.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.chars().take(TITLE_CHARS).collect()
}

impl Sessions {
    pub(super) fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether the session runs, and why it ended when its CLI ended by itself.
    pub(super) fn state_of(&self, id: &str) -> (SessionState, Option<String>) {
        let live = self.live();
        match live.entries.get(id) {
            Some(Entry::Running(handle)) => (handle.state, None),
            Some(Entry::Starting { .. }) => (SessionState::Running, None),
            None => (
                SessionState::Ended,
                live.ended
                    .get(id)
                    .filter(|e| e.by == EndedBy::Agent)
                    .and_then(|e| e.exit_reason.clone()),
            ),
        }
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

    /// Registers a session as starting; one more start for its generation.
    pub(super) fn register_start(
        &self,
        id: &str,
        agent_id: &str,
    ) -> Result<StartGuard<'_>, SessionError> {
        let (sender, receiver) = watch::channel(());
        let mut live = self.live();
        live.entries.insert(
            id.to_string(),
            Entry::Starting {
                agent_id: agent_id.to_string(),
                done: receiver,
            },
        );
        live.counters.entry(id.to_string()).or_default().generation += 1;
        Ok(StartGuard {
            sessions: self,
            id: id.to_string(),
            armed: true,
            _done: sender,
        })
    }

    /// Starts the agent's CLI, given up after [`DRIVER_TIMEOUT`] (the future is dropped, and
    /// with it the CLI, K112).
    pub(super) async fn start_live(
        &self,
        env: &AgentEnv,
        kind: &str,
        dir: Option<&str>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, SessionError> {
        let driver = self.driver(kind).unwrap_or(&UNSUPPORTED);
        let ctx = AgentCtx {
            env,
            dir: dir.map(Path::new),
        };
        match tokio::time::timeout(DRIVER_TIMEOUT, driver.start(ctx, spec)).await {
            Err(_) => Err(SessionError::AgentStartFailed(TIMEOUT_REASON.to_string())),
            Ok(Err(e)) => Err(SessionError::AgentStartFailed(driver_reason(&e))),
            Ok(Ok(live)) => Ok(live),
        }
    }

    /// Turns a starting session into a running one under the lock, sends `kind` with `view`
    /// (before the actor sends anything), and starts its actor.
    pub(super) fn run_actor(
        &self,
        mut guard: StartGuard<'_>,
        agent_id: &str,
        live: Box<dyn LiveSession>,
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
                    commands: commands.clone(),
                    state: SessionState::Running,
                    ending: false,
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
            live,
            receiver,
            ended_tx,
            counters,
        );
        tokio::spawn(actor.run());
        commands
    }

    /// Starts a new session in `cwd` and sends it `text` (K22, K114). Run in its own task, so
    /// a caller that goes away does not leave half a session.
    pub async fn create(
        &self,
        agent_id: &str,
        cwd: &str,
        text: &str,
    ) -> Result<SessionView, SessionError> {
        let this = self.clone();
        let (agent_id, cwd, text) = (agent_id.to_string(), cwd.to_string(), text.to_string());
        tokio::spawn(async move { this.create_now(&agent_id, &cwd, &text).await })
            .await
            .map_err(db::internal)?
    }

    async fn create_now(
        &self,
        agent_id: &str,
        cwd: &str,
        text: &str,
    ) -> Result<SessionView, SessionError> {
        if text.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        let env = self.env()?;
        let agent = self.usable_agent(env, agent_id).await?;
        let folder: PathBuf = self.working_folder(env, cwd).await?;
        let id = ulid::Ulid::new().to_string();
        let guard = self.register_start(&id, &agent.id)?;
        let spec = StartSpec {
            cwd: folder.clone(),
            resume: None,
        };
        let mut live = self
            .start_live(env, &agent.kind, agent.dir.as_deref(), spec)
            .await?;
        let new = db::NewSession {
            id: id.clone(),
            agent_id: agent.id.clone(),
            agent_session_id: live.agent_session_id().to_string(),
            cwd: folder.to_string_lossy().into_owned(),
            title: title_of(text),
            updated_at: self.clock.now(),
        };
        let row = match self.with_db(move |conn| db::insert(conn, &new)).await {
            Ok(row) => row,
            Err(SessionError::AgentNotFound) => {
                live.kill();
                return Err(SessionError::AgentNotFound);
            }
            Err(other) => {
                live.kill();
                return Err(SessionError::Internal(other.to_string()));
            }
        };
        let facts = self.facts_of(&row).await?;
        let view = row.view(SessionState::Running, None, &facts);
        let commands = self.run_actor(guard, &agent.id, live, "session.added", &view);
        // The first prompt goes through the queue as any other; its result is the actor's.
        let (reply, answer) = oneshot::channel();
        let prompt = Command::Prompt {
            text: text.to_string(),
            reply,
        };
        if commands.send(prompt).is_ok() {
            let _ = answer.await;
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

    /// A running session's content as its actor holds it; `None` when it does not run.
    pub(super) async fn live_items(&self, id: &str) -> Option<Snapshot> {
        let handle = self.settle(id).await?;
        let (reply, answer) = oneshot::channel();
        handle.commands.send(Command::Items { reply }).ok()?;
        answer.await.ok()
    }
}

impl Sessions {
    /// Queues a prompt in a running session; answers its queue id (`p<n>`). Sent to the agent
    /// as typed, once the turn before it ended (decision 3, K21, K22).
    pub async fn prompt(&self, id: &str, text: &str) -> Result<String, SessionError> {
        if text.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        let text = text.to_string();
        self.ask(id, |reply| Command::Prompt { text, reply }).await
    }

    /// Stops the running turn and drops the queued prompts; answers once the agent did
    /// (decision 17, K128). Nothing to stop is `Ok` at once.
    pub async fn interrupt(&self, id: &str) -> Result<(), SessionError> {
        self.ask(id, |reply| Command::Interrupt { reply }).await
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
}
