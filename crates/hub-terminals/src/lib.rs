mod api;
mod beats;
mod busy;
mod db;
mod display;
mod errors;
mod heard;
mod hooks;
mod input;
mod output;
mod rules;
pub mod screen;
mod sending;
mod socket;
mod terminals;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod viewer;

use std::sync::Arc;
use std::time::Duration;

use hub_base::clock::Clock;
use hub_base::store::Migration;
use hub_base::{AuthState, BaseHooks, Part, PartEnv};
use hub_folders::Folders;
use hub_platform::pty::PtyHost;
use tokio::sync::watch;

pub use hooks::Hooks;
pub use rules::rules;
pub use terminals::Terminals;

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 36,
    sql: include_str!("../migrations/0036_terminals.sql"),
}];

const SOCKETS_GRACE: Duration = Duration::from_secs(2);

pub struct Deps {
    pub pty: Arc<dyn PtyHost>,
    pub folders: Arc<Folders>,
}

#[derive(Clone)]
pub struct TerminalsState {
    pub terminals: Arc<Terminals>,
    pub(crate) hooks: Hooks,
    pub(crate) base_hooks: BaseHooks,
    pub(crate) auth: AuthState,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) closing: watch::Receiver<bool>,
    pub(crate) sockets: Arc<watch::Sender<()>>,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<TerminalsState>, String> {
    let terminals = Terminals::load(env, deps, hooks.clone()).await?;
    let looking = busy::follow(&terminals, hooks.busy_every(), env.closing.clone());
    let sockets = Arc::new(watch::Sender::new(()));
    let state = TerminalsState {
        terminals,
        hooks,
        base_hooks: env.hooks.clone(),
        auth: env.auth.clone(),
        clock: env.clock.clone(),
        closing: env.closing.clone(),
        sockets: sockets.clone(),
    };
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(|| {
            Box::pin(async move {
                let _ = tokio::time::timeout(SOCKETS_GRACE, sockets.closed()).await;
                let _ = looking.await;
            })
        }),
    })
}
