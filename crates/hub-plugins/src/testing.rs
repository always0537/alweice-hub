//! What the tests of this crate and of those that use it share.

mod fake_plugins;
mod helpers;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::PartEnv;
use hub_base::store::Migration;
use hub_folders::Folders;
use tokio::sync::mpsc;

use crate::{Deps, Hooks, PlaceError, PluginsState, SessionPlaces};

pub use fake_plugins::{FakePlugins, Files, found, own, read_files, some_files};
pub use helpers::*;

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
    /// With no kind of agent (the crates of the adapters are not this one's to use) and no
    /// session: the folders follow none. Nobody listens to the notices.
    pub fn for_test(env: &PartEnv) -> Deps {
        let config = &env.config;
        let bus = env.bus.clone();
        let git = Hooks::default().git();
        let folders = Folders::new(env.db.clone(), git, move |id, folder| {
            bus.publish(
                "session.patch",
                Some(id),
                serde_json::json!({ "folder": folder }),
            );
        });
        folders.set_log(env.log.clone());
        Deps {
            kinds: Kinds::new(&[]),
            agent_env: config.home.clone().map(|home| AgentEnv {
                home,
                search_path: config
                    .search_path
                    .clone()
                    .or_else(|| std::env::var_os("PATH")),
            }),
            folders,
            places: Arc::new(NoSessions),
            notices: mpsc::unbounded_channel().0,
        }
    }
}

impl PluginsState {
    /// Sends an event of `kind` as the plugins send theirs.
    pub fn publish(&self, kind: &str, data: serde_json::Value) {
        (self.plugins.0.settings.publish)(kind, data);
    }
}

struct NoSessions;

#[async_trait]
impl SessionPlaces for NoSessions {
    async fn place_of(&self, _id: &str) -> Result<(String, PathBuf), PlaceError> {
        Err(PlaceError::NotFound)
    }

    fn switches_of(&self, _id: &str) -> Option<BTreeMap<String, bool>> {
        None
    }
}
