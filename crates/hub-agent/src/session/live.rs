//! A live session: an agent's CLI kept running, talked with one prompt at a time.

use std::path::PathBuf;

use super::{Answer, DriverError, ExistingSession, HubCommand, SessionEvent};

/// What [`super::SessionDriver::start`] starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSpec {
    /// The folder the agent works in: normalized, and known to exist.
    pub cwd: PathBuf,
    /// The agent's id of the session to go on with; `None` starts a new one.
    pub resume: Option<String>,
    /// The Hub's MCP endpoint and guide for this launch; `None` starts the agent as before.
    pub agent_mcp: Option<AgentMcpSpec>,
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
}

/// The key is a secret: `{:?}` shows `"<redacted>"` in its place.
impl std::fmt::Debug for AgentMcpSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentMcpSpec")
            .field("mcp_url", &self.mcp_url)
            .field("key", &"<redacted>")
            .field("guide_text", &self.guide_text)
            .field("guide_file", &self.guide_file)
            .field("extra_dirs", &self.extra_dirs)
            .field("auto_allow", &self.auto_allow)
            .finish()
    }
}

/// The answer of the agent to [`LiveSession::interrupt`], [`LiveSession::stop_task`],
/// [`LiveSession::set_model`], [`LiveSession::set_mode`] or [`LiveSession::rename`]: `Ok(())`
/// once it took effect, `Err(DriverError::Rejected(..))` when the agent refused. The sender is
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
/// `interrupt`, `stop_task`, `rename` and `list_existing` are the caller's). `prompt`,
/// `run_command` and `answer` only send.
#[async_trait::async_trait]
pub trait LiveSession: Send {
    /// The agent's id for this session.
    fn agent_session_id(&self) -> &str;

    /// The next event. When the CLI ends the last one is [`SessionEvent::Exited`], then `None`
    /// for good. Cancel-safe (see above).
    async fn next_event(&mut self) -> Option<SessionEvent>;

    /// Sends a prompt. `Err(DriverError::Exited)` once the CLI has ended.
    async fn prompt(&mut self, text: &str) -> Result<(), DriverError>;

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

    /// Asks the agent to switch models. Only sends the request and notes it as waiting for an
    /// answer, then returns a [`Reply`] at once; `next_event` hands back the agent's answer when
    /// it reads it, with a `model_changed` event when it took effect. It never waits inside
    /// `&mut self` (K104).
    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError>;

    /// As [`set_model`](Self::set_model), for the mode; the event is `mode_changed`.
    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError>;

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
