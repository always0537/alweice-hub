use std::path::Path;

use async_trait::async_trait;
use hub_agent_base::session::PluginSwitches;

#[async_trait]
pub trait LaunchPlugins: Send + Sync {
    async fn for_launch(&self, agent: &str, cwd: &Path) -> Result<Option<PluginSwitches>, String>;
}
