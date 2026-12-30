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

pub mod live {
    pub use hub_base::testing::{PASSWORD, wait_until};
}

pub mod machines {
    pub use hub_base::testing::{browser, eventually, with_token};
}

pub type TestCore = PartCore<PluginsState, Hooks>;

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

pub fn start() -> TestCore {
    start_telling(mpsc::unbounded_channel().0)
}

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
