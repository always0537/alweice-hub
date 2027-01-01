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
pub(crate) struct Away {
    pub machine: String,
    pub runs_another_version: bool,
}

impl Away {
    pub(super) fn why(&self) -> String {
        let machine = &self.machine;
        match self.runs_another_version {
            true => {
                format!("{machine} runs another version of Alweice Hub. Update it first.")
            }
            false => format!("{machine} is offline."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    Here(Here),
    NotReadYet,
    Gone(String),
    Offline(Away),
}

#[async_trait]
pub(crate) trait Outside: Send + Sync {
    async fn look(&self, target: &Target) -> Look;

    async fn is_read(&self, machine: &str);

    async fn reach(&self, machine: &str);

    fn tell(&self, schedule: &str, name: &str, waits_for: Option<&str>);

    fn out_of_quota_until(&self, machine: &str, agent: &str) -> Option<i64>;

    fn is_updating(&self) -> bool;

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError>;

    async fn start(&self, machine: &str, run: NewRun) -> Result<StartedRun, ActError>;
}
