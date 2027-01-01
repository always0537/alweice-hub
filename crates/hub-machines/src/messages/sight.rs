use std::time::Duration;

use async_trait::async_trait;
use hub_live::tool::ToolOutcome;
use serde_json::Value;

use super::{InboxError, Mail};
use crate::machines::MachineId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Running,
    Ended,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InSight {
    pub id: String,
    pub title: String,
    pub agent_name: String,
    pub cwd: String,
    pub updated_at: i64,
    pub reach: Reach,
    pub on: Option<MachineId>,
    pub machine_name: String,
    pub is_worker: bool,
    pub is_lead: bool,
    pub unread: i64,
    pub is_run_elsewhere: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handed {
    Delivered,
    Refused(String),
    Offline,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    Up,
    Offline,
    StillTrying,
}

#[async_trait]
pub trait Sight: Send + Sync {
    async fn seen_by(&self, session: &str) -> Result<Vec<InSight>, InboxError>;

    async fn reach(&self, machine: &str, within: Duration) -> Reached;

    async fn send(&self, to: &str, mail: &Mail, within: Duration) -> Option<Handed>;

    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome>;
}
