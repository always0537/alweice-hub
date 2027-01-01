use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::{Answer, DriverError, ExistingSession, HubCommand, Prompt, SessionEvent};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSpec {
    pub cwd: PathBuf,
    pub resume: Option<String>,
    pub agent_mcp: Option<AgentMcpSpec>,
    pub plugins: Option<PluginSwitches>,
    pub variables: Variables,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Variables(pub BTreeMap<String, String>);

impl Variables {
    pub fn give_to(&self, cmd: &mut Command) {
        cmd.envs(&self.0);
    }
}

impl fmt::Debug for Variables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSwitches {
    pub market: String,
    pub hub: String,
    pub folders: PathBuf,
    pub switches: BTreeMap<String, bool>,
}

impl PluginSwitches {
    pub fn by_id(&self) -> impl Iterator<Item = (String, bool)> {
        self.switches
            .iter()
            .map(|(name, on)| (format!("{name}@{}", self.market), *on))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct AgentMcpSpec {
    pub mcp_url: String,
    pub key: String,
    pub guide_text: String,
    pub guide_file: PathBuf,
    pub extra_dirs: Vec<PathBuf>,
    pub auto_allow: Vec<String>,
    /// A command line with the name of every tool can get longer than Windows takes.
    pub allow_all: bool,
}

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

pub type Reply = tokio::sync::oneshot::Receiver<Result<(), DriverError>>;

pub type ListReply = tokio::sync::oneshot::Receiver<Result<Vec<ExistingSession>, DriverError>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextParts {
    pub used: u64,
    pub size: u64,
    pub parts: Vec<ContextPart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPart {
    pub name: String,
    pub tokens: u64,
}

pub type ContextReply = tokio::sync::oneshot::Receiver<Result<ContextParts, DriverError>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WordsFrom {
    User,
    Lead,
}

#[async_trait::async_trait]
pub trait LiveSession: Send {
    fn agent_session_id(&self) -> &str;

    async fn next_event(&mut self) -> Option<SessionEvent>;

    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError>;

    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        let _ = (prompt_id, prompt);
        Err(DriverError::Rejected(
            "this agent cannot take a message while it works".into(),
        ))
    }

    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        let _ = force;
        Err(DriverError::Rejected(
            "this agent cannot read messages at once".into(),
        ))
    }

    fn can_send_now(&self) -> bool {
        false
    }

    fn tells_settled(&self) -> bool {
        false
    }

    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        Err(DriverError::Rejected(format!(
            "{} is not supported",
            cmd.name()
        )))
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError>;

    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        let _ = task_id;
        Err(DriverError::Rejected(
            "this agent cannot stop a single task".into(),
        ))
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError>;

    async fn refuse(
        &mut self,
        request_id: &str,
        words: &str,
        from: WordsFrom,
    ) -> Result<(), DriverError> {
        let _ = (request_id, words, from);
        Err(DriverError::Rejected(
            "this agent cannot take a reply to a request".into(),
        ))
    }

    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError>;

    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError>;

    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let _ = effort;
        Err(DriverError::Rejected(
            "this agent cannot switch the effort".into(),
        ))
    }

    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        let _ = title;
        Ok(None)
    }

    async fn list_existing(&mut self) -> Result<Option<ListReply>, DriverError> {
        Ok(None)
    }

    async fn context_parts(&mut self) -> Result<Option<ContextReply>, DriverError> {
        Ok(None)
    }

    async fn close(&mut self);

    fn kill(&mut self);
}
