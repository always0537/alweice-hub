use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::http::Method;
use hub_base::PartEnv;
use hub_machines::MachinesState;
use hub_machines::hub::SCHEDULES;
use hub_machines::machines::Machines;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{Asker, Asking};
use hub_teams::OtherMachine;
use hub_teams::act::ActError;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(crate) mod api;
mod end;
mod here;
mod kept;
mod run;
#[cfg(test)]
mod tests;

use here::RunsHere;
use kept::{KeptRuns, NotHere, Runner};

use crate::Hooks;

pub use here::AgentVariables;
pub use run::run;

const PATH: &str = "/api/schedule-scripts";

const ANSWER_WAIT: Duration = Duration::from_secs(30);

pub(crate) const NOT_FOUND: &str = "SCRIPT_NOT_FOUND";
const NOT_HERE: &str = "This script is not running here.";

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
    machines: Arc<Machines>,
    asker: Asker,
    variables: Arc<OnceLock<Arc<dyn AgentVariables>>>,
}

impl Scripts {
    pub(crate) fn new(env: &PartEnv, machines: &MachinesState, hooks: &Hooks) -> Scripts {
        let variables = Arc::default();
        let search_path = env.config.search_path.clone();
        let here = RunsHere {
            search_path: search_path.or_else(|| std::env::var_os("PATH")),
            variables: Arc::clone(&variables),
        };
        Scripts::run_by(Arc::new(here), variables, machines, hooks)
    }

    fn run_by(
        runner: Arc<dyn Runner>,
        variables: Arc<OnceLock<Arc<dyn AgentVariables>>>,
        machines: &MachinesState,
        hooks: &Hooks,
    ) -> Scripts {
        Scripts(Arc::new(Inner {
            runs: KeptRuns::new(runner, hooks.script_wait()),
            machines: machines.machines.clone(),
            asker: machines.asker(),
            variables,
        }))
    }

    pub async fn ask(
        &self,
        machine: &str,
        request: ScriptRequest,
    ) -> Result<ScriptAnswer, ActError> {
        if machine == LOCAL {
            let answer = self.0.runs.ask(request).await;
            return answer.map_err(|NotHere| ActError::refused(NOT_FOUND, NOT_HERE));
        }
        let (asker, machines) = (self.0.asker.clone(), (*self.0.machines).clone());
        let asking = Asking {
            session: None,
            launching: None,
            method: Method::POST,
            path: PATH.to_string(),
            body: Some(json!(request)),
        };
        let machine = OtherMachine::new(asker, machines, machine);
        let answer = machine.ask_with(SCHEDULES, asking, ANSWER_WAIT).await?;
        serde_json::from_value(answer).map_err(|_| ActError::Unknown)
    }

    pub fn set_variables(&self, variables: Arc<dyn AgentVariables>) {
        let _ = self.0.variables.set(variables);
    }

    pub(crate) async fn stop(&self) {
        self.0.runs.stop().await;
    }
}
