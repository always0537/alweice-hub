use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hub_base::log::Log;
use hub_machines::MachinesState;
use hub_machines::machines::Route;
use hub_machines::machines::datalink::LOCAL;
use hub_teams::TeamsState;
use hub_teams::act::{ActError, NewRun, RunStatus};
use hub_teams::acting::Place;
use hub_teams::live::{LiveSessions, Seen};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use tokio::time::timeout;
use ulid::Ulid;

use super::outside::{AGENT_GONE, Here, Look, MACHINE_GONE, Outside, SESSION_GONE};
use super::team::{Team, is_open};
use crate::schedule::{InFolder, Target, Work};
use crate::scripts::{ScriptAnswer, ScriptRequest, Scripts};

const RUN_ENDED: &str = "session.run";
const MACHINE_MOVED: &str = "machine.state";

#[cfg(test)]
mod tests;

pub(crate) struct ThisHub {
    pub machines: MachinesState,
    pub teams: TeamsState,
    pub scripts: Scripts,
    pub notices: UnboundedSender<Value>,
    pub log: Log,
    pub news: watch::Sender<u64>,
}

impl ThisHub {
    pub(crate) async fn listen(self: Arc<Self>) {
        let bus = &self.machines.bus;
        let subscribe = || bus.subscribe(bus.seq(), None);
        let relay = self.machines.relay();
        let (mut here, mut there) = (subscribe(), relay.subscribe(&[]));
        loop {
            let is_news = tokio::select! {
                event = here.next() => match event {
                    Some(event) => [RUN_ENDED, MACHINE_MOVED].contains(&event.kind.as_str()),
                    None => {
                        here = subscribe();
                        true
                    }
                },
                event = there.next() => match event {
                    Some(event) => event.kind == RUN_ENDED,
                    None => {
                        there = relay.subscribe(&[]);
                        true
                    }
                },
            };
            if is_news {
                self.news.send_modify(|news| *news += 1);
            }
        }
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

    fn is_known(&self, machine: &str) -> bool {
        machine == LOCAL || self.machines.machines.get(&machine.to_string()).is_some()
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

    async fn start(&self, machine: &str, run: NewRun) -> Result<RunStatus, ActError> {
        self.teams.acting().start_run(machine, run).await
    }

    async fn status(&self, machine: &str, id: Ulid) -> Result<RunStatus, ActError> {
        self.teams.acting().run(machine, id).await
    }

    async fn forget(&self, machine: &str, id: Ulid) {
        if let Err(e) = self.teams.acting().forget_run(machine, id).await {
            self.log
                .error(&format!("Couldn't forget the record of run {id}: {e}"));
        }
    }

    async fn team(&self, lead: &Place) -> Option<Team> {
        self.teams.caught_up().await;
        let live = self.teams.live();
        if !live.is_whole(&lead.machine) {
            return None;
        }
        let of_lead = |led_by: Option<&str>| led_by == Some(lead.session.as_str());
        let mut workers = live.all();
        workers.retain(|seen| of_lead(seen.session.led_by()));
        let is_in_between = |seen: &Seen| {
            let machine = &seen.place.machine;
            let is_read_again = seen.is_online && !live.is_whole(machine);
            is_open(seen) && (is_read_again || self.machines.machines.is_followed(machine))
        };
        if workers.iter().any(is_in_between) {
            return None;
        }
        Some(Team {
            lead: live.get(lead),
            workers,
            opens_another: live.is_opening_for(&lead.session),
        })
    }

    async fn end(&self, session: &Place) -> Result<(), ActError> {
        self.teams.acting().end(session).await
    }

    fn team_changes(&self) -> watch::Receiver<u64> {
        self.teams.live().changes()
    }

    fn run_news(&self) -> watch::Receiver<u64> {
        self.news.subscribe()
    }
}
