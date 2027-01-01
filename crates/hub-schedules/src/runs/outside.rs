use async_trait::async_trait;
use hub_teams::act::{ActError, NewRun, RunStatus};
use tokio::sync::watch;
use ulid::Ulid;

use crate::schedule::Target;
use crate::scripts::{ScriptAnswer, ScriptRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Here {
    pub agent_id: String,
    pub cwd: String,
}

#[async_trait]
pub(crate) trait Outside: Send + Sync {
    async fn look(&self, target: &Target) -> Here;

    fn is_out_of_quota(&self, machine: &str, agent: &str) -> bool;

    fn is_updating(&self) -> bool;

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError>;

    async fn start(&self, machine: &str, run: NewRun) -> Result<RunStatus, ActError>;

    async fn status(&self, machine: &str, id: Ulid) -> Result<RunStatus, ActError>;

    async fn forget(&self, machine: &str, id: Ulid);

    fn run_news(&self) -> watch::Receiver<u64>;
}
