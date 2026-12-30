pub mod act;
pub mod acting;
mod check;
#[cfg(test)]
mod fake;
mod follow;
mod hooks;
mod hubs;
pub mod live;
mod remote;
pub mod session;
mod state;
mod turns;

use std::sync::Arc;

use axum::Router;
use hub_base::paths::PathRule;
use hub_base::store::{Migration, hub_id};
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;

use check::{Hub, NoDuties};
use hubs::OtherHubs;

pub use hooks::Hooks;
pub use state::TeamsState;

const TEAMS: bool = false;

pub const MIGRATIONS: &[Migration] = &[];

pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

pub struct Deps {
    pub machines: MachinesState,
}

pub async fn assemble(env: &PartEnv, deps: Deps, hooks: Hooks) -> Result<Part<TeamsState>, String> {
    let own_id = env.db.call(|conn| hub_id(conn)).await?;
    let own = Hub {
        id: own_id.ok_or("This Hub has no id.")?,
        machine: env.config.computer_name.clone(),
    };
    let hubs = OtherHubs {
        asker: deps.machines.asker(),
        machines: (*deps.machines.machines).clone(),
        relay: deps.machines.relay(),
    };
    Ok(Part {
        router: Router::new(),
        state: TeamsState::new(hooks.teams(), env, own, Arc::new(hubs), Arc::new(NoDuties)),
        stop: Box::new(|| Box::pin(async {})),
    })
}
