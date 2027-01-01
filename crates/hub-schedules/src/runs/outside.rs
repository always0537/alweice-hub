use async_trait::async_trait;
use hub_teams::act::{ActError, NewRun, RunStatus};
use hub_teams::acting::Place;
use tokio::sync::watch;
use ulid::Ulid;

use super::team::Team;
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

    fn is_known(&self, machine: &str) -> bool;

    fn tell(&self, schedule: &str, name: &str);

    fn out_of_quota_until(&self, machine: &str, agent: &str) -> Option<i64>;

    fn is_updating(&self, machine: &str) -> bool;

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError>;

    async fn start(&self, machine: &str, run: NewRun) -> Result<RunStatus, ActError>;

    async fn status(&self, machine: &str, id: Ulid) -> Result<RunStatus, ActError>;

    async fn forget(&self, machine: &str, id: Ulid);

    async fn team(&self, lead: &Place) -> Option<Team>;

    async fn end(&self, session: &Place) -> Result<(), ActError>;

    fn team_changes(&self) -> watch::Receiver<u64>;

    fn run_news(&self) -> watch::Receiver<u64>;
}
