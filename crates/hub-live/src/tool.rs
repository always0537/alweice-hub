use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

#[async_trait::async_trait]
pub trait AgentTool: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn input_schema(&self) -> serde_json::Value;
    fn auto_allow(&self) -> bool;
    fn is_given(&self, _ctx: &ToolContext) -> bool {
        true
    }
    fn prepare(&self, ctx: &ToolContext) -> Result<ToolPrep, ToolError>;
    async fn call(&self, ctx: &ToolContext, args: serde_json::Value) -> ToolOutcome;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolContext {
    pub session: String,
    pub cwd: PathBuf,
    pub data_dir: PathBuf,
    pub opened_by_schedule: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPrep {
    pub extra_dirs: Vec<PathBuf>,
    pub guide: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOutcome {
    Ok(String),
    Err(String),
    Mcp { content: Vec<Value>, is_error: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asker {
    pub session: String,
    pub agent: String,
    pub kind: String,
    pub cwd: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub agent: String,
    pub kind: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSwitches {
    pub starts_on: bool,
    pub agents: BTreeMap<String, bool>,
    pub projects: BTreeMap<String, BTreeMap<String, bool>>,
}

impl ServiceSwitches {
    pub fn starting(starts_on: bool) -> ServiceSwitches {
        ServiceSwitches {
            starts_on,
            agents: BTreeMap::new(),
            projects: BTreeMap::new(),
        }
    }

    pub fn is_on(&self, place: &Place) -> bool {
        let project = place.project.as_ref();
        let kinds = project.and_then(|project| self.projects.get(project));
        let of_project = kinds.and_then(|kinds| kinds.get(&place.kind));
        let set = of_project.or_else(|| self.agents.get(&place.agent));
        set.copied().unwrap_or(self.starts_on)
    }
}

#[async_trait::async_trait]
pub trait ToolSource: Send + Sync {
    async fn tools(&self, asker: &Asker, from: Option<&str>) -> Vec<ToolDef>;
    async fn call(
        &self,
        asker: &Asker,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called;
    async fn decide(&self, asker: &Asker, tool: &str) -> Decision;
    fn changed(&self) -> watch::Receiver<u64>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDef {
    pub service: String,
    pub name: String,
    pub title: Option<String>,
    pub description: String,
    pub input_schema: Value,
    pub annotations: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GivenAccount {
    pub service: String,
    pub service_name: String,
    pub account: AccountRef,
    pub about: String,
    pub tools: Vec<ToolDef>,
    pub switches: ServiceSwitches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Approved {
    Once,
    Session,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Called {
    Done(ToolOutcome),
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Go,
    Ask,
    Refused(String),
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests;
