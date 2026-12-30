//! A live session: an agent's CLI kept running, given prompts between turns and while one runs.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use tokio::process::Command;

use super::{Answer, DriverError, ExistingSession, HubCommand, Prompt, SessionEvent};

/// What [`super::SessionDriver::start`] starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSpec {
    /// The folder the agent works in: normalized, and known to exist.
    pub cwd: PathBuf,
    /// The agent's id of the session to go on with; `None` starts a new one.
    pub resume: Option<String>,
    /// The Hub's MCP endpoint and guide for this launch; `None` starts the agent as before.
    pub agent_mcp: Option<AgentMcpSpec>,
    /// The plugins turned on and off for this project; `None`, like no switches, starts the
    /// agent with the plugins its account has on.
    pub plugins: Option<PluginSwitches>,
    /// What the agent finds in its environment besides what the Hub's own has.
    pub variables: Variables,
}

/// Environment variables and their values, which can be secrets: `{:?}` shows neither. No name is
/// empty or has a `=` or a NUL, no value has a NUL: the caller sees to that.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Variables(pub BTreeMap<String, String>);

impl Variables {
    /// Gives them to `cmd`, in place of the ones of the same names it would inherit. What an
    /// adapter sets or removes itself comes after this, so that it wins.
    pub fn give_to(&self, cmd: &mut Command) {
        cmd.envs(&self.0);
    }
}

impl fmt::Debug for Variables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// The Hub's plugins turned on and off for the project an agent starts in. Only for this
/// launch: neither the project's files nor the agent's own settings are changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSwitches {
    /// The name of the Hub's marketplace.
    pub market: String,
    /// The whole `hub_id`.
    pub hub: String,
    /// The folder with what an agent that takes no switches is given instead
    /// ([`crate::plugins::PluginDriver::uses_folders`]): `on/<name>` has the plugin, `off/<name>`
    /// excludes it. The caller prepares it.
    pub folders: PathBuf,
    /// Each plugin's name (checked by the caller to be one) and whether it is on.
    pub switches: BTreeMap<String, bool>,
}

impl PluginSwitches {
    /// Each plugin's id in an agent that tells plugins apart by marketplace, and whether it is
    /// on.
    pub fn by_id(&self) -> impl Iterator<Item = (String, bool)> {
        self.switches
            .iter()
            .map(|(name, on)| (format!("{name}@{}", self.market), *on))
    }
}

/// The MCP endpoint and the guide the Hub gives one launch of an agent (PRD-24 I6), so the
/// agent can call the Hub's own tools. Copied from the core's launch ticket.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentMcpSpec {
    /// The endpoint, `http://127.0.0.1:<port>/mcp`.
    pub mcp_url: String,
    /// The key of this launch, sent as `Authorization: Bearer <key>`.
    pub key: String,
    /// The guide for the agent, as text.
    pub guide_text: String,
    /// The same guide, as a file.
    pub guide_file: PathBuf,
    /// Folders the agent may use besides its own.
    pub extra_dirs: Vec<PathBuf>,
    /// The tools the agent may call without asking: tool names without any prefix
    /// (`render_html`).
    pub auto_allow: Vec<String>,
    /// Whether `auto_allow` has every tool of this launch. The agent is then told of the server
    /// alone: a command line with every name can get longer than Windows takes.
    pub allow_all: bool,
}

/// The key is a secret: `{:?}` shows `"<redacted>"` in its place.
impl fmt::Debug for AgentMcpSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentMcpSpec")
            .field("mcp_url", &self.mcp_url)
            .field("key", &"<redacted>")
            .field("guide_text", &self.guide_text)
            .field("guide_file", &self.guide_file)
            .field("extra_dirs", &self.extra_dirs)
            .field("auto_allow", &self.auto_allow)
            .field("allow_all", &self.allow_all)
            .finish()
    }
}

/// The answer of the agent to [`LiveSession::interrupt`], [`LiveSession::send_now`],
/// [`LiveSession::stop_task`], [`LiveSession::set_model`], [`LiveSession::set_mode`],
/// [`LiveSession::set_effort`] or [`LiveSession::rename`]: `Ok(())` once it took effect (for `send_now`, once accepted), `Err(DriverError::Rejected(..))` when the agent refused. The sender is
/// dropped when the CLI ends first (the caller takes that as exited).
pub type Reply = tokio::sync::oneshot::Receiver<Result<(), DriverError>>;

/// The answer of the agent to [`LiveSession::list_existing`]. As with [`Reply`], the sender is
/// dropped when the CLI ends first.
pub type ListReply = tokio::sync::oneshot::Receiver<Result<Vec<ExistingSession>, DriverError>>;

/// A session whose agent CLI is running.
///
/// The caller keeps no lock while it waits: it runs [`next_event`](Self::next_event) and its
/// commands in one `select!`, so `next_event` must be cancel-safe (K44). When its future is
/// dropped part way, nothing is lost: no event, no half-read line. Whatever an adapter has read
/// but not yet handed out (the rest of a line that makes several events, a delay not over yet)
/// lives in its fields, not in the future. Every implementation has a test that its next
/// `next_event` still gets whole events after another branch of a `select!` won.
///
/// No method keeps a timer: the caller bounds the waits (the 8 seconds of `set_*`,
/// `interrupt`, `send_now`, `stop_task`, `rename` and `list_existing` are the caller's, and so
/// is any limit on how long a prompt stays unread). `prompt`, `add_prompt`, `run_command` and
/// `answer` only send.
#[async_trait::async_trait]
pub trait LiveSession: Send {
    /// The agent's id for this session.
    fn agent_session_id(&self) -> &str;

    /// The next event. When the CLI ends the last one is [`SessionEvent::Exited`], then `None`
    /// for good. Cancel-safe (see above).
    async fn next_event(&mut self) -> Option<SessionEvent>;

    /// Sends a prompt, when no turn runs. `Err(DriverError::Exited)` once the CLI has ended.
    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError>;

    /// Gives the agent a prompt while a turn runs (also while it compacts or waits for an
    /// answer). Only sends. May be called again before the agent has read the last one; it reads
    /// them in the order of the calls. Until it is read the prompt is unread, and it ends in one
    /// of these events, which carry `prompt_id`:
    /// - `prompt_taken`: the agent read it, with `mid_turn` true in the turn that was running.
    ///   When that turn ends first, `turn_ended` comes as usual and the prompt stays unread; a
    ///   new `turn_started` and `prompt_taken` with `mid_turn` false follow;
    /// - `prompt_dropped`: it will never be read.
    ///
    /// When the turn turns out to have ended already, the adapter starts a new one, as `prompt`
    /// does. When the protocol takes no prompt at the moment, the adapter keeps it, sends it as
    /// soon as it can, and drops it on an interrupt like any other. On `Err` there is no event
    /// for it. The default: `Err(DriverError::Rejected("this agent cannot take a message while it
    /// works"))`.
    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        let _ = (prompt_id, prompt);
        Err(DriverError::Rejected(
            "this agent cannot take a message while it works".into(),
        ))
    }

    /// Makes the agent read every unread prompt at once. First cancels the requests still
    /// waiting, each reported as `request_closed` (cancelled). `force` false uses the way that
    /// disturbs the agent least; true means that did not work, and stops the step it is in. A
    /// stop made for this is no end of the turn: no `turn_ended`, the same turn goes on. Returns
    /// a [`Reply`] at once, as `interrupt`: it only says the agent accepted this, and
    /// `prompt_taken` says a prompt was read. With nothing unread the `Reply` is already `Ok`.
    /// The default: `Err(DriverError::Rejected("this agent cannot read messages at once"))`.
    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        let _ = force;
        Err(DriverError::Rejected(
            "this agent cannot read messages at once".into(),
        ))
    }

    /// Whether [`send_now`](Self::send_now) works. Answered from what the adapter knows, without
    /// asking the agent: the caller asks on every read of the conversation. The default: `false`.
    fn can_send_now(&self) -> bool {
        false
    }

    /// Runs one of the Hub's commands (see [`super::command`]). Like `prompt` it only sends.
    /// Every command is a turn: once this returns `Ok`, the adapter hands out `turn_started`
    /// first and `turn_ended` last. For [`HubCommand::Compact`], `turn_started` is followed by
    /// `compact_started` (`manual`), and that turn's `compact_ended` comes before its
    /// `turn_ended`. On `Err` the adapter hands out no event for it. The default refuses every
    /// command: `Rejected("<name> is not supported")`.
    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        Err(DriverError::Rejected(format!(
            "{} is not supported",
            cmd.name()
        )))
    }

    /// Interrupts the turn. The adapter refuses or cancels the requests still waiting, the way
    /// its protocol does, and reports each as `request_closed` (cancelled). It sends the
    /// interrupt, notes that an answer is due, and returns a [`Reply`] at once; the agent's
    /// answer is handed back when `next_event` reads it (as for `set_*`, K104, K128). A protocol
    /// whose interrupt is a notification with no answer returns a `Reply` that is already `Ok`.
    ///
    /// The adapter also reports each prompt still unread (see [`add_prompt`](Self::add_prompt));
    /// the caller concludes nothing by itself. `prompt_dropped` with no `reason` is a promise
    /// that the agent will not read it. When the agent cannot take it back, it is
    /// `prompt_deferred` instead: the next `prompt` makes the agent read it too, and its
    /// `prompt_taken` comes before the agent reads the new one. A `run_command` in between does
    /// not read it.
    async fn interrupt(&mut self) -> Result<Reply, DriverError>;

    /// Stops one piece of work the agent runs (a task of `Background`), by its id. Only sends the
    /// request and notes that an answer is due, then returns a [`Reply`] at once, as `interrupt`.
    /// The default: `Err(DriverError::Rejected("this agent cannot stop a single task"))`.
    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        let _ = task_id;
        Err(DriverError::Rejected(
            "this agent cannot stop a single task".into(),
        ))
    }

    /// Answers a request the agent made. The answer was checked with
    /// [`super::Request::check`] before; the adapter only checks that the request exists.
    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError>;

    /// Refuses a request still waiting, because the person answered it with a message instead:
    /// `words`, which the agent was already given as a prompt, so the adapter passes them on only
    /// where that prompt does not reach. The turn goes on. Reported as `request_closed`
    /// (answered, with the label [`super::REPLIED`]). The default:
    /// `Err(DriverError::Rejected("this agent cannot take a reply to a request"))`.
    async fn refuse(&mut self, request_id: &str, words: &str) -> Result<(), DriverError> {
        let _ = (request_id, words);
        Err(DriverError::Rejected(
            "this agent cannot take a reply to a request".into(),
        ))
    }

    /// Asks the agent to switch models. Only sends the request and notes it as waiting for an
    /// answer, then returns a [`Reply`] at once; `next_event` hands back the agent's answer when
    /// it reads it, with a `model_changed` event when it took effect. It never waits inside
    /// `&mut self` (K104).
    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError>;

    /// As [`set_model`](Self::set_model), for the mode; the event is `mode_changed`.
    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError>;

    /// As [`set_model`](Self::set_model), for the effort of the model in use; the event is
    /// `effort_changed`. The default:
    /// `Err(DriverError::Rejected("this agent cannot switch the effort"))`.
    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let _ = effort;
        Err(DriverError::Rejected(
            "this agent cannot switch the effort".into(),
        ))
    }

    /// Asks the agent to take `title` as the user's own name of the session. Like `set_model`:
    /// only sends and returns a `Reply` at once; the answer comes back through `next_event`.
    /// `Ok(None)` when the agent has no public way to do it; the default.
    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        let _ = title;
        Ok(None)
    }

    /// Asks the running agent for the sessions it has in this session's folder, as
    /// [`super::SessionDriver::list_existing`] gives them. Like `set_model`: only sends and
    /// returns a [`ListReply`] at once; the answer comes back through `next_event`, with no
    /// event of its own, also while a turn runs. `Ok(None)` when this agent's sessions are not
    /// listed through its running CLI; the default.
    async fn list_existing(&mut self) -> Result<Option<ListReply>, DriverError> {
        Ok(None)
    }

    /// Asks the agent to end by itself (closes stdin, or the protocol's close). Does not wait.
    async fn close(&mut self);

    /// Kills the CLI and everything it started.
    fn kill(&mut self);
}
