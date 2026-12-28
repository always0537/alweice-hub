use std::path::Path;

use async_trait::async_trait;
use hub_agent_base::session::PluginSwitches;

/// Which plugins an agent is given for the project it starts in.
#[async_trait]
pub trait LaunchPlugins: Send + Sync {
    /// What the agent with the id `agent` is given when it starts in `cwd`; `None` when nothing is
    /// set there. `Err` is why the agent must not start.
    async fn for_launch(&self, agent: &str, cwd: &Path) -> Result<Option<PluginSwitches>, String>;
}
