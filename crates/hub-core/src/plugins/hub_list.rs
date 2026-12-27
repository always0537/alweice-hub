//! `GET /api/plugins/hub`: what the Hub itself knows of its plugins. Only its database and its
//! folders are read, so it is there at once, whatever the agents do.

use serde::Serialize;

use super::agents::{Asked, agents};
use super::list::{MarketplaceView, read_folders};
use super::service::{Plugins, Progress};

/// The body.
#[derive(Serialize)]
pub(crate) struct HubList {
    git: bool,
    agents: Vec<AgentView>,
    marketplaces: Vec<MarketplaceView>,
    plugins: Vec<()>,
    #[serde(flatten)]
    progress: Progress,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentView {
    id: String,
    name: String,
    kind: String,
    kind_name: String,
    available: bool,
    reason: Option<String>,
}

impl Plugins {
    pub(crate) async fn hub_list(&self) -> Result<HubList, String> {
        let inner = &self.0;
        let (agents, folders) = tokio::join!(agents(inner, None), read_folders(inner));
        let (agents, folders) = (agents?, folders?);
        Ok(HubList {
            git: inner.settings.git.is_some(),
            agents: agents.into_iter().map(agent_view).collect(),
            marketplaces: folders.marketplaces,
            plugins: Vec::new(),
            progress: self.progress(),
        })
    }
}

fn agent_view(agent: Asked) -> AgentView {
    AgentView {
        kind: agent.kind().to_string(),
        kind_name: agent.kind_name,
        id: agent.view.id,
        name: agent.view.name,
        available: agent.view.available,
        reason: agent.view.reason,
    }
}
