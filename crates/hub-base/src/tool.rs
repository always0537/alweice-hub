//! What a tool the Hub gives its agents implements (I9), and the types around it.

use std::fmt;
use std::path::PathBuf;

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
}

/// Why `prepare` failed; logged with the tool's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
