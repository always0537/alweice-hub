mod act;
mod api;
mod board;
mod calls;
mod ctx;
mod hooks;
pub mod hosts;
mod pull;
mod pulls;
#[cfg(test)]
mod rig;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod text;

use std::sync::Arc;

use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};

pub use calls::{CallError, ServiceCalls};
pub use ctx::{HostCtx, Memo};
pub use hooks::Hooks;
pub use pull::{Build, Merge, Method, Person, PersonStatus, Pull, PullId, Reason};

use pulls::Pulls;

pub const MIGRATIONS: &[Migration] = &[];

pub fn rules() -> Vec<PathRule> {
    [Exact("/api/pulls"), Prefix("/api/pulls/")]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..PathRule::new(path)
        })
        .to_vec()
}

pub struct Deps {
    pub calls: Arc<dyn ServiceCalls>,
}

#[derive(Clone)]
pub struct PullsState {
    pulls: Pulls,
}

pub async fn assemble(env: &PartEnv, deps: Deps, hooks: Hooks) -> Result<Part<PullsState>, String> {
    let pulls = Pulls::start(deps.calls, env.clock.clone(), &env.bus, hooks.hosts());
    let state = PullsState {
        pulls: pulls.clone(),
    };
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { pulls.stop().await })),
    })
}

#[cfg(test)]
mod tests;
