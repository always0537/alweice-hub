use async_trait::async_trait;
use hub_teams::act::{ActError, NewRun, StartedRun};

use crate::schedule::Target;
use crate::scripts::{ScriptAnswer, ScriptRequest};

pub(super) const SESSION_GONE: &str = "The conversation is gone.";
pub(super) const AGENT_GONE: &str = "The agent is gone.";
pub(super) const MACHINE_GONE: &str = "The machine is gone.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Here {
    pub agent_id: String,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    Here(Here),
    NotReadYet,
    Gone(String),
    Offline(String),
}

#[async_trait]
pub(crate) trait Outside: Send + Sync {
    async fn look(&self, target: &Target) -> Look;

    async fn is_read(&self, machine: &str);

    fn tell(&self, schedule: &str, name: &str);

    fn out_of_quota_until(&self, machine: &str, agent: &str) -> Option<i64>;

    fn is_updating(&self) -> bool;

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError>;

    async fn start(&self, machine: &str, run: NewRun) -> Result<StartedRun, ActError>;
}
