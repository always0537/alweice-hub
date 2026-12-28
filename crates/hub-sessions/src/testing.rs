//! What the tests of this crate and of those that use it share.

pub mod live;
pub mod quota;

use hub_agent_base::{AgentEnv, Kinds};
use hub_base::PartEnv;
use hub_base::store::Migration;
use tokio::sync::watch;

use crate::Deps;

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [
        hub_base::store::MIGRATIONS,
        hub_files::MIGRATIONS,
        hub_folders::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat()
}

impl Deps {
    /// With no kind of agent (the crates of the adapters are not this one's to use), no tool of
    /// another part and no browser.
    pub async fn for_test(env: &PartEnv) -> Deps {
        let config = &env.config;
        let files = hub_files::assemble(
            env,
            hub_files::Deps::for_test(env),
            hub_files::Hooks::default(),
        )
        .await
        .expect("the files part");
        let (browsers_tx, browsers) = watch::channel(0);
        // The quota service ends once the sender is gone.
        std::mem::forget(browsers_tx);
        Deps {
            kinds: Kinds::new(&[]),
            agent_env: config.home.clone().map(|home| AgentEnv {
                home,
                search_path: config
                    .search_path
                    .clone()
                    .or_else(|| std::env::var_os("PATH")),
            }),
            files: files.state,
            tools: Vec::new(),
            browsers,
            notices: None,
        }
    }
}
