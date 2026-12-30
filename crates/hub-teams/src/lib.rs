pub mod act;
pub mod acting;
#[cfg(test)]
mod fake;
mod follow;
mod hooks;
mod hubs;
pub mod live;
mod remote;
pub mod session;
mod state;

use std::sync::Arc;

use axum::Router;
use hub_base::paths::PathRule;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;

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
    let hubs = OtherHubs {
        asker: deps.machines.asker(),
        machines: (*deps.machines.machines).clone(),
        relay: deps.machines.relay(),
    };
    Ok(Part {
        router: Router::new(),
        state: TeamsState::new(hooks.teams(), env, Arc::new(hubs)),
        stop: Box::new(|| Box::pin(async {})),
    })
}
