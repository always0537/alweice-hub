use std::sync::{Arc, OnceLock};

use hub_base::PartEnv;
use serde::{Deserialize, Serialize};

mod end;
mod here;
mod kept;
mod run;
#[cfg(test)]
mod tests;

use here::RunsHere;
use kept::KeptRuns;

use crate::Hooks;

pub use here::AgentVariables;
pub use run::run;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRequest {
    pub id: String,
    pub command: Vec<String>,
    pub cwd: String,
    pub agent_id: String,
    pub seconds: u64,
    #[serde(default)]
    pub ask: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ScriptAnswer {
    Running,
    Over(Over),
    NotStarted(NotStarted),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Over {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotStartedCode {
    CwdNotFound,
    CommandNotFound,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotStarted {
    pub code: NotStartedCode,
    pub why: String,
}

impl NotStarted {
    pub(crate) fn other(why: impl ToString) -> NotStarted {
        NotStarted {
            code: NotStartedCode::Other,
            why: why.to_string(),
        }
    }
}

#[derive(Clone)]
pub struct Scripts(Arc<Inner>);

struct Inner {
    runs: KeptRuns,
    variables: Arc<OnceLock<Arc<dyn AgentVariables>>>,
}

impl Scripts {
    pub(crate) fn new(env: &PartEnv, hooks: &Hooks) -> Scripts {
        let variables = Arc::default();
        let search_path = env.config.search_path.clone();
        let here = RunsHere {
            search_path: search_path.or_else(|| std::env::var_os("PATH")),
            variables: Arc::clone(&variables),
        };
        Scripts(Arc::new(Inner {
            runs: KeptRuns::new(Arc::new(here), hooks.script_wait()),
            variables,
        }))
    }

    pub fn set_variables(&self, variables: Arc<dyn AgentVariables>) {
        let _ = self.0.variables.set(variables);
    }

    pub(crate) async fn stop(&self) {
        self.0.runs.stop().await;
    }
}
