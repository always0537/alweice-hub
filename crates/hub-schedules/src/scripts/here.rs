use std::ffi::OsString;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use hub_agent_base::session::Variables;

use super::kept::Runner;
use super::{NotStarted, ScriptAnswer, ScriptRequest, run};

#[async_trait]
pub trait AgentVariables: Send + Sync {
    async fn of(&self, agent: &str) -> Result<Variables, String>;
}

pub(crate) struct RunsHere {
    pub search_path: Option<OsString>,
    pub variables: Arc<OnceLock<Arc<dyn AgentVariables>>>,
}

impl RunsHere {
    async fn variables_of(&self, agent: &str) -> Result<Variables, String> {
        let variables = self.variables.get().ok_or("The Hub is still starting.")?;
        variables.of(agent).await
    }
}

#[async_trait]
impl Runner for RunsHere {
    async fn run(&self, request: &ScriptRequest) -> ScriptAnswer {
        match self.variables_of(&request.agent_id).await {
            Ok(variables) => run(request, &variables, self.search_path.as_deref()).await,
            Err(why) => ScriptAnswer::NotStarted(NotStarted::other(why)),
        }
    }
}
