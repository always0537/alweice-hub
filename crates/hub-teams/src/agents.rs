use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use serde::Serialize;

use crate::act::{ActError, Agents};
use crate::live::LiveSessions;
use crate::state::Inner;

#[cfg(test)]
mod tests;

const USABLE: &str = "ok";

#[derive(Serialize)]
struct ListedAgent {
    name: String,
    kind: String,
    default: bool,
    usable: bool,
}

fn is_true(holds: &bool) -> bool {
    *holds
}

#[derive(Serialize)]
struct ListedMachine {
    machine: String,
    agents: Vec<ListedAgent>,
    #[serde(skip_serializing_if = "is_true")]
    online: bool,
}

#[derive(Serialize)]
struct List {
    machines: Vec<ListedMachine>,
}

fn listed(live: &LiveSessions, machine: &str, known: Agents) -> Vec<ListedAgent> {
    let agents = known.agents.into_iter();
    agents
        .map(|agent| ListedAgent {
            default: known.default_agent_id.as_ref() == Some(&agent.id),
            usable: agent.status == USABLE && live.paused(machine, &agent.id).is_none(),
            name: agent.name,
            kind: agent.kind_name,
        })
        .collect()
}

impl Inner {
    pub(crate) async fn list_agents(&self) -> ToolOutcome {
        let mut asked = Vec::new();
        for machine in self.machines() {
            let (acting, id) = (self.acting.clone(), machine.id.clone());
            let asking = machine
                .is_online
                .then(|| tokio::spawn(async move { acting.agents(&id).await }));
            asked.push((machine.id, machine.name, asking));
        }
        let mut machines = Vec::new();
        for (id, machine, asking) in asked {
            let Some(asking) = asking else {
                machines.push(ListedMachine {
                    machine,
                    agents: Vec::new(),
                    online: false,
                });
                continue;
            };
            match asking.await.unwrap_or(Err(ActError::Unknown)) {
                Ok(known) => machines.push(ListedMachine {
                    agents: listed(&self.live, &id, known),
                    machine,
                    online: true,
                }),
                Err(why) if id == LOCAL => return ToolOutcome::Err(why.to_string()),
                Err(_) => {}
            }
        }
        ToolOutcome::Ok(serde_json::to_string(&List { machines }).unwrap_or_default())
    }
}
