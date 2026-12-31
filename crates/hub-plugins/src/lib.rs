//! What comes from a marketplace is not trusted; nothing in it is ever run.

pub mod address;
mod agents;
#[cfg(test)]
mod alone;
mod api;
mod auto;
mod backups;
mod checks;
mod errors;
mod fill;
mod folder;
pub mod git;
mod hooks;
mod hub_list;
pub mod inspect;
mod installed;
mod list;
pub mod market;
mod marketplaces;
mod moves;
mod notices;
mod outside;
mod own_copies;
pub mod package;
mod pending;
mod places;
mod project_git;
mod project_moves;
mod project_place;
mod project_sync;
mod project_view;
pub mod projects;
mod removals;
pub mod service;
mod settings;
mod settle;
#[cfg(test)]
mod store;
mod switch_folders;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod updates;

use std::sync::Arc;

use hub_agent_base::{AgentEnv, Kinds};
use hub_base::bus::Bus;
use hub_base::log::Log;
use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_folders::Folders;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use projects::ProjectPlugins;
use service::{Plugins, Publish, Settings};

pub use hooks::Hooks;
pub use places::{PlaceError, SessionPlaces};

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 21,
        sql: include_str!("../migrations/0021_plugins.sql"),
    },
    Migration {
        number: 22,
        sql: include_str!("../migrations/0022_project_plugins.sql"),
    },
    Migration {
        number: 23,
        sql: include_str!("../migrations/0023_plugin_pending.sql"),
    },
    Migration {
        number: 26,
        sql: include_str!("../migrations/0026_plugin_settings.sql"),
    },
    Migration {
        number: 27,
        sql: include_str!("../migrations/0027_plugin_removals.sql"),
    },
    Migration {
        number: 28,
        sql: include_str!("../migrations/0028_project_switches.sql"),
    },
    Migration {
        number: 29,
        sql: include_str!("../migrations/0029_project_files.sql"),
    },
    Migration {
        number: 30,
        sql: include_str!("../migrations/0030_plugin_auto.sql"),
    },
];

pub fn rules() -> Vec<PathRule> {
    [Exact("/api/plugins"), Prefix("/api/plugins/")]
        .map(|path| PathRule {
            forward: Forward::BrowserOnly,
            ..PathRule::new(path)
        })
        .to_vec()
}

pub struct Deps {
    pub kinds: Kinds,
    pub agent_env: Option<AgentEnv>,
    pub folders: Arc<Folders>,
    pub places: Arc<dyn SessionPlaces>,
    pub notices: UnboundedSender<Value>,
}

#[derive(Clone)]
pub struct PluginsState {
    pub plugins: Plugins,
    pub project_plugins: ProjectPlugins,
    places: Arc<dyn SessionPlaces>,
    log: Log,
}

fn publish_on(bus: &Arc<Bus>) -> Publish {
    let bus = Arc::downgrade(bus);
    Arc::new(move |kind, data| {
        if let Some(bus) = bus.upgrade() {
            bus.publish(kind, None, data);
        }
    })
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<PluginsState>, String> {
    let plugins = Plugins::start(Settings {
        data_dir: env.config.data_dir.clone(),
        agent_env: deps.agent_env,
        kinds: deps.kinds,
        drivers: hooks.drivers(),
        db: env.db.clone(),
        clock: env.clock.clone(),
        log: env.log.clone(),
        git: hooks.git(),
        limit: hooks.job_limit(),
        settle_limit: hooks.settle_limit(),
        sync: hooks.sync(),
        keep: hooks.job_keep(),
        auto: hooks.auto_updates(),
        publish: publish_on(&env.bus),
        notices: deps.notices,
    })
    .await?;
    let project_plugins = ProjectPlugins::new(&plugins, deps.folders);
    project_plugins.start();
    let state = PluginsState {
        plugins: plugins.clone(),
        project_plugins,
        places: deps.places,
        log: env.log.clone(),
    };
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { plugins.shutdown().await })),
    })
}

#[cfg(test)]
mod tests;
