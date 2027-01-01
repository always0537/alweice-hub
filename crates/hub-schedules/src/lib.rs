mod hooks;
mod state;
pub mod times;

use axum::Router;
use hub_base::paths::PathRule;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;
use hub_teams::TeamsState;

pub use hooks::Hooks;
pub use state::SchedulesState;

pub const MIGRATIONS: &[Migration] = &[];

pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

pub struct Deps {
    pub machines: MachinesState,
    pub teams: TeamsState,
}

pub async fn assemble(
    _env: &PartEnv,
    _deps: Deps,
    _hooks: Hooks,
) -> Result<Part<SchedulesState>, String> {
    Ok(Part {
        router: Router::new(),
        state: SchedulesState {},
        stop: Box::new(|| Box::pin(async {})),
    })
}
