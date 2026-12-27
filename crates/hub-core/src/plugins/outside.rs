//! `GET /api/plugins/outside/{agent}`: the plugins in one agent that are not the Hub's.

use serde::Serialize;

use super::agents::agents;
use super::service::Plugins;

/// The body.
#[derive(Serialize)]
pub(crate) struct Outside {
    error: Option<String>,
    plugins: Vec<()>,
}

impl Plugins {
    /// `None` when there is no agent with the id `agent`.
    pub(crate) async fn outside(&self, agent: &str) -> Result<Option<Outside>, String> {
        let found = agents(&self.0, Some(agent)).await?.pop();
        Ok(found.map(|_| Outside {
            error: None,
            plugins: Vec::new(),
        }))
    }
}
