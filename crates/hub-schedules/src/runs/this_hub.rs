use std::time::Duration;

use async_trait::async_trait;
use hub_machines::MachinesState;
use hub_machines::machines::Route;
use hub_machines::machines::datalink::LOCAL;
use hub_teams::TeamsState;
use hub_teams::act::{ActError, NewRun, StartedRun};
use hub_teams::acting::Place;
use hub_teams::live::LiveSessions;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::timeout;

use super::outside::{AGENT_GONE, Here, Look, MACHINE_GONE, Outside, SESSION_GONE};
use crate::schedule::{InFolder, Target, Work};
use crate::scripts::{ScriptAnswer, ScriptRequest, Scripts};

#[cfg(test)]
mod tests;

pub(crate) struct ThisHub {
    pub machines: MachinesState,
    pub teams: TeamsState,
    pub scripts: Scripts,
    pub notices: UnboundedSender<Value>,
}

impl ThisHub {
    fn is_known(&self, machine: &str) -> bool {
        machine == LOCAL || self.machines.machines.get(&machine.to_string()).is_some()
    }

    fn is_up(&self, machine: &str) -> bool {
        let route = || self.machines.machines.route(&machine.to_string());
        machine == LOCAL || matches!(route(), Route::Up { .. })
    }

    async fn first_try(&self, machine: &str) {
        let machines = &self.machines.machines;
        machines.first_try_over(&machine.to_string()).await;
    }

    async fn look_for_agent(&self, machine: &str, folder: &InFolder) -> Look {
        let here = Look::Here(Here {
            agent_id: folder.agent_id.clone(),
            cwd: folder.cwd.clone(),
        });
        match self.teams.acting().agents(machine).await {
            Ok(known) if known.agents.iter().all(|one| one.id != folder.agent_id) => {
                Look::Gone(AGENT_GONE.to_string())
            }
            Err(ActError::Offline { machine }) => Look::Offline(machine),
            Ok(_) | Err(ActError::Refused { .. } | ActError::Unknown) => here,
        }
    }
}

#[async_trait]
impl Outside for ThisHub {
    async fn look(&self, target: &Target) -> Look {
        let machine = target.machine.as_str();
        if !self.is_known(machine) {
            return Look::Gone(MACHINE_GONE.to_string());
        }
        if timeout(Duration::ZERO, self.first_try(machine))
            .await
            .is_err()
        {
            return Look::NotReadYet;
        }
        self.teams.caught_up().await;
        if !self.is_up(machine) {
            let view = self.machines.machines.get(&target.machine);
            let name = view.map_or_else(|| target.machine_name.clone(), |view| view.name);
            return Look::Offline(name);
        }
        let live = self.teams.live();
        if !live.is_whole(machine) {
            return Look::NotReadYet;
        }
        match &target.work {
            Work::Folder(folder) => self.look_for_agent(machine, folder).await,
            Work::Session(session) => match live.get(&Place::new(machine, session)) {
                Some(seen) => Look::Here(Here {
                    agent_id: seen.session.agent_id,
                    cwd: seen.session.cwd,
                }),
                None => Look::Gone(SESSION_GONE.to_string()),
            },
        }
    }

    async fn is_read(&self, machine: &str) {
        self.first_try(machine).await;
        self.teams.caught_up().await;
        let is_settled = |live: &LiveSessions| live.is_whole(machine) || !live.is_online(machine);
        self.teams.live().wait_until(is_settled).await;
    }

    fn tell(&self, schedule: &str, name: &str) {
        let notice = json!({ "schedule": schedule, "name": name });
        let _ = self.notices.send(notice);
    }

    fn out_of_quota_until(&self, machine: &str, agent: &str) -> Option<i64> {
        let paused = self.teams.live().paused(machine, agent);
        paused.map(|paused| paused.until)
    }

    fn is_updating(&self) -> bool {
        self.machines.is_updating()
    }

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError> {
        self.scripts.ask(machine, ask).await
    }

    async fn start(&self, machine: &str, run: NewRun) -> Result<StartedRun, ActError> {
        self.teams.acting().start_run(machine, run).await
    }
}
