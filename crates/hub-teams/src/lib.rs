pub mod act;
pub mod acting;
mod hooks;
mod remote;
pub mod session;
mod state;

use axum::Router;
use hub_base::paths::PathRule;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;

use acting::Acting;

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

pub async fn assemble(
    _env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<TeamsState>, String> {
    let machines = &deps.machines;
    let acting = Acting::new(machines.asker(), (*machines.machines).clone());
    Ok(Part {
        router: Router::new(),
        state: TeamsState::new(hooks.teams(), acting),
        stop: Box::new(|| Box::pin(async {})),
    })
}
