pub mod act;
pub mod acting;
mod agents;
mod answers;
mod api;
mod changes;
mod check;
mod decisions;
#[cfg(test)]
mod fake;
mod follow;
mod handing;
mod hooks;
mod hubs;
mod letters;
pub mod live;
mod notices;
mod open;
mod order;
mod other_machine;
mod passing;
mod progress;
mod remote;
mod reports;
pub mod session;
mod sight;
mod state;
mod tools;
mod turns;

use std::sync::Arc;

use hub_base::paths::PathMatch::Prefix;
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;

use check::Hub;
use hubs::OtherHubs;

pub use hooks::Hooks;
pub use hubs::Machine;
pub use open::{NOT_KNOWN, TOOL_WAIT, agent_id, offline, text_of};
pub use other_machine::OtherMachine;
pub use remote::Waits;
pub use sight::{Around, sees};
pub use state::TeamsState;

pub const MIGRATIONS: &[Migration] = &[];

pub fn rules() -> Vec<PathRule> {
    vec![PathRule {
        forward: Forward::Refused,
        ..PathRule::new(Prefix("/api/teams/"))
    }]
}

pub struct Deps {
    pub machines: MachinesState,
}

pub async fn assemble(env: &PartEnv, deps: Deps, hooks: Hooks) -> Result<Part<TeamsState>, String> {
    let own = Hub {
        id: deps.machines.hub_id.clone(),
        machine: env.config.computer_name.clone(),
    };
    let hubs = OtherHubs {
        asker: deps.machines.asker(),
        machines: (*deps.machines.machines).clone(),
        relay: deps.machines.relay(),
        waits: hooks.waits(),
    };
    let machines = deps.machines.clone();
    let tell = Arc::new(move |notice| machines.notify_on_behalf(notice));
    let state = TeamsState::new(env, own, Arc::new(hubs), tell);
    deps.machines.set_sight(state.sight());
    deps.machines.set_notice_gate(state.notice_gate());
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(|| Box::pin(async {})),
    })
}
