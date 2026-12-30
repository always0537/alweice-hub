//! What a tool the Hub gives its agents implements (I9), and the types around it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

/// The versions of MCP the Hub speaks, newest first, to its agents and to services.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

/// One tool of the agent MCP endpoint, for example the picture tool.
#[async_trait::async_trait]
pub trait AgentTool: Send + Sync {
    /// The name the agent calls the tool by.
    fn name(&self) -> &'static str;
    /// What the tool does and how to use it, with every rule the agent must follow. The agent
    /// reads it each launch (`tools/list`), so a change reaches every conversation; the guide
    /// does not, it stays with the conversation (ADR-24-2).
    fn description(&self) -> &'static str;
    /// The JSON Schema of the tool's arguments.
    fn input_schema(&self) -> serde_json::Value;
    /// Allowed when the Hub starts the agent, without asking the user.
    fn auto_allow(&self) -> bool;
    /// Runs before an agent starts; returns the extra folders this tool needs and its part of
    /// the guide, if any. On an error the tool is left out of that launch.
    fn prepare(&self, ctx: &ToolContext) -> Result<ToolPrep, ToolError>;
    /// One call; the MCP result (a text, or an error text the agent sees with `isError`).
    async fn call(&self, ctx: &ToolContext, args: serde_json::Value) -> ToolOutcome;
}

/// The conversation an agent was started for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolContext {
    pub session: String,
    /// The conversation's folder.
    pub cwd: PathBuf,
    /// The core's data folder (`ServerConfig::data_dir`).
    pub data_dir: PathBuf,
}

/// What a tool needs for one launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPrep {
    /// Folders the agent must be able to write to besides its own.
    pub extra_dirs: Vec<PathBuf>,
    /// The tool's part of the guide: only what changes how the agent behaves without being
    /// asked (for example, drawing a picture where it would answer in text), and what is only
    /// known at launch (for example, a folder's path). How to use the tool belongs in its
    /// description. `None` for a tool the agent picks up by itself when a task needs it: its
    /// description is enough.
    pub guide: Option<String>,
}

/// The result of one call: `Err` is sent with `isError: true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOutcome {
    Ok(String),
    Err(String),
    /// What the tool of an outside service answered, passed on as it is.
    Mcp {
        content: Vec<Value>,
        is_error: bool,
    },
}

/// Who calls a tool: known as the agent starts, and the same for as long as it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asker {
    pub session: String,
    /// The agent's id.
    pub agent: String,
    /// The kind of the agent.
    pub kind: String,
    /// The conversation's folder.
    pub cwd: PathBuf,
}

/// Where a service is on or off. Goes from one Hub to another as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// The agent's id.
    pub agent: String,
    /// The kind of the agent.
    pub kind: String,
    /// The key of the project the session works in; `None` when nobody can tell.
    pub project: Option<String>,
}

/// Where the user turned one service off or on, on one machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSwitches {
    /// The ids of the agents it is off for.
    pub off: BTreeSet<String>,
    /// Whether it is on, by the key of the project and the kind of agent.
    pub projects: BTreeMap<String, BTreeMap<String, bool>>,
}

impl ServiceSwitches {
    /// What is set for the project counts before what is set for the agent; without either it is on.
    pub fn is_on(&self, place: &Place) -> bool {
        let project = place.project.as_ref();
        let kinds = project.and_then(|project| self.projects.get(project));
        let of_project = kinds.and_then(|kinds| kinds.get(&place.kind));
        of_project.map_or_else(|| !self.off.contains(&place.agent), |on| *on)
    }
}

/// Tools another part gives the agents besides the Hub's own, and what it decides about each call.
#[async_trait::async_trait]
pub trait ToolSource: Send + Sync {
    /// The tools `asker` gets as it starts. `from`: the number of the list the Hub that owns the
    /// session sent along, for one of another Hub.
    async fn tools(&self, asker: &Asker, from: Option<&str>) -> Vec<ToolDef>;
    /// Does one call, or says that the user has to be asked first; `approved` is what they said.
    async fn call(
        &self,
        asker: &Asker,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called;
    /// What [`ToolSource::call`] would do now without an approval. Does nothing.
    async fn decide(&self, asker: &Asker, tool: &str) -> Decision;
    /// Goes up by one when the settings, a sign-in or what is allowed changes.
    fn changed(&self) -> watch::Receiver<u64>;
}

/// A tool of a [`ToolSource`], as the agents get it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDef {
    /// What the service is called; for the user, not for the agent.
    pub service: String,
    /// The name the agent calls the tool by.
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub input_schema: Value,
    pub annotations: Option<Value>,
}

/// What one Hub gives a session it starts on another machine, for one service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenService {
    pub tools: Vec<ToolDef>,
    /// Those of the machine the session runs on.
    pub switches: ServiceSwitches,
}

/// What the user said when asked about a call. Goes from one Hub to another as JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Approved {
    Once,
    /// This tool, for the rest of the session.
    Session,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Called {
    Done(ToolOutcome),
    /// Nothing was done: the user has to be asked.
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Go,
    Ask,
    /// With what the agent is told.
    Refused(String),
    /// Whoever decides could not be asked.
    Unreachable,
}

/// Why `prepare` failed; logged with the tool's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests;
