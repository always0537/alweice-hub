//! A core with the plugins part and the agents part, served in-process on a free port, and the
//! helpers of `hub_base::testing`. Every kind of agent is there; there are no sessions, so no
//! project is known and removing an agent leaves it in the list.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub mod hub;
pub mod plugins;

pub use hub_base::testing::*;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hub_agent::{Kinds, adapters};
use hub_agents::{AgentChanges, ChangeError};
use hub_base::Part;
use hub_base::paths::PathRules;
use hub_plugins::{Hooks, PluginsState};
use serde_json::Value;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

/// These two modules have the names they have in `tests/common` of hub-core, so a test moved from
/// there keeps its `use` lines.
pub mod live {
    pub use hub_base::testing::{PASSWORD, wait_until};
}

pub mod machines {
    pub use hub_base::testing::{browser, eventually, with_token};
}

pub type TestCore = PartCore<PluginsState, Hooks>;

/// What the whole core does for the plugins when an agent is added or removed.
struct PluginsChanges(PluginsState);

#[async_trait]
impl AgentChanges for PluginsChanges {
    async fn removing(&self, _id: &str) -> Result<(), ChangeError> {
        self.0.plugins.sync_projects();
        Ok(())
    }

    fn changed(&self) {
        self.0.plugins.fill();
        self.0.plugins.sync_projects();
    }
}

/// No password is set.
pub fn start() -> TestCore {
    start_telling(mpsc::unbounded_channel().0)
}

/// [`start`], and what the core has to tell of the plugins: the same end after every restart.
pub fn start_with_notices() -> (TestCore, UnboundedReceiver<Value>) {
    let (notices, told) = mpsc::unbounded_channel();
    (start_telling(notices), told)
}

fn start_telling(notices: UnboundedSender<Value>) -> TestCore {
    let migrations = [
        hub_plugins::testing::migrations(),
        hub_agents::MIGRATIONS.to_vec(),
    ];
    PartCore::start(
        PathRules::new([hub_plugins::rules(), hub_agents::rules()].concat()),
        migrations.concat(),
        Hooks::default(),
        move |env, hooks| {
            let (env, notices) = (env.clone(), notices.clone());
            Box::pin(async move {
                // As in the `TestCore` of hub-core: no test is asked for more than it expects.
                let hooks = Hooks {
                    sync: hooks.sync.or(Some(Duration::from_secs(60 * 60))),
                    auto_updates: hooks.auto_updates.or(Some(false)),
                    ..hooks
                };
                let deps = hub_plugins::Deps {
                    kinds: Kinds::new(adapters::ALL),
                    notices,
                    ..hub_plugins::Deps::for_test(&env)
                };
                let plugins = hub_plugins::assemble(&env, deps, hooks).await?;
                let deps = hub_agents::Deps {
                    kinds: Kinds::new(adapters::ALL),
                    changes: Arc::new(PluginsChanges(plugins.state.clone())),
                    ..hub_agents::Deps::for_test(&env)
                };
                let agents = hub_agents::assemble(&env, deps, ()).await?;
                Ok(Part {
                    router: plugins.router.merge(agents.router),
                    state: plugins.state,
                    stop: Box::new(move || {
                        Box::pin(async move {
                            (plugins.stop)().await;
                            (agents.stop)().await;
                        })
                    }),
                })
            })
        },
    )
}
