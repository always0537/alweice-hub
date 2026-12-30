mod api;
mod beats;
mod busy;
mod db;
mod display;
mod errors;
mod hooks;
mod input;
mod output;
mod rules;
pub mod screen;
mod socket;
mod terminals;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod viewer;

use std::sync::Arc;

use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_folders::Folders;
use hub_platform::pty::PtyHost;

pub use hooks::Hooks;
pub use rules::rules;
pub use terminals::Terminals;

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 36,
    sql: include_str!("../migrations/0036_terminals.sql"),
}];

pub struct Deps {
    pub pty: Arc<dyn PtyHost>,
    pub folders: Arc<Folders>,
}

#[derive(Clone)]
pub struct TerminalsState {
    pub terminals: Arc<Terminals>,
    pub(crate) hooks: Hooks,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<TerminalsState>, String> {
    let terminals = Terminals::load(env, deps).await?;
    let looking = busy::follow(&terminals, hooks.busy_every(), env.closing.clone());
    let state = TerminalsState { terminals, hooks };
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(|| {
            Box::pin(async move {
                let _ = looking.await;
            })
        }),
    })
}
