use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use hub_machines::machines::relay::{Relay, RemoteEvent, RemoteSubscription};
use hub_machines::machines::{MachineState, MachineView, Machines, Needs};
use hub_machines::messages::Asker;

use crate::act::TeamSessions;
use crate::other_machine::OtherMachine;
use crate::remote::{FEATURE, RemoteSessions, Waits};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub hub: Option<String>,
    pub is_online: bool,
    pub has_teams: bool,
}

impl Machine {
    fn of(machine: MachineView, hub: Option<String>) -> Machine {
        Machine {
            hub,
            is_online: machine.state == MachineState::Connected && machine.compatible,
            has_teams: machine.features.iter().any(|feature| feature == FEATURE),
            id: machine.id,
            name: machine.name,
        }
    }
}

#[async_trait]
pub(crate) trait Feed: Send {
    async fn next(&mut self) -> Option<Arc<RemoteEvent>>;
}

#[async_trait]
impl Feed for RemoteSubscription {
    async fn next(&mut self) -> Option<Arc<RemoteEvent>> {
        RemoteSubscription::next(self).await
    }
}

#[async_trait]
pub(crate) trait Hubs: Send + Sync {
    fn machines(&self) -> Vec<Machine>;

    async fn reach(&self, machine: &str) -> bool;

    fn on(&self, machine: &str) -> Arc<dyn TeamSessions>;

    fn feed(&self) -> Box<dyn Feed>;

    fn run_of(&self, machine: &str) -> Option<String>;

    async fn last_list(&self, machine: &str) -> Option<String>;

    async fn owners_on(&self, machine: &str) -> HashMap<String, String>;
}

pub(crate) struct OtherHubs {
    pub asker: Asker,
    pub machines: Machines,
    pub relay: Relay,
    pub waits: Waits,
}

#[async_trait]
impl Hubs for OtherHubs {
    fn machines(&self) -> Vec<Machine> {
        let machines = self.machines.list().into_iter();
        machines
            .map(|machine| {
                let row = self.machines.row(&machine.id);
                Machine::of(machine, row.and_then(|row| row.remote_hub_id))
            })
            .collect()
    }

    async fn reach(&self, machine: &str) -> bool {
        let machine = machine.to_string();
        self.machines.reach(&machine, Needs::Hub).await
    }

    fn on(&self, machine: &str) -> Arc<dyn TeamSessions> {
        let (asker, machines) = (self.asker.clone(), self.machines.clone());
        let machine = OtherMachine::new(asker, machines, machine);
        Arc::new(RemoteSessions::new(machine, self.waits))
    }

    fn feed(&self) -> Box<dyn Feed> {
        Box::new(self.relay.subscribe(&[]))
    }

    fn run_of(&self, machine: &str) -> Option<String> {
        self.relay.runs().remove(machine)
    }

    async fn last_list(&self, machine: &str) -> Option<String> {
        self.machines.session_cache(&machine.to_string()).await
    }

    async fn owners_on(&self, machine: &str) -> HashMap<String, String> {
        self.machines.own_sessions(&machine.to_string()).await
    }
}

#[cfg(test)]
mod tests;
