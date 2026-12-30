use std::sync::Arc;

use async_trait::async_trait;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::PartEnv;
use hub_base::store::Migration;

use crate::{AgentChanges, ChangeError, Deps};

pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    pub fn for_test(env: &PartEnv) -> Deps {
        let config = &env.config;
        Deps {
            kinds: Kinds::new(&[]),
            agent_env: config.home.clone().map(|home| AgentEnv {
                home,
                search_path: config
                    .search_path
                    .clone()
                    .or_else(|| std::env::var_os("PATH")),
            }),
            changes: Arc::new(NoParts),
        }
    }
}

struct NoParts;

#[async_trait]
impl AgentChanges for NoParts {
    async fn removing(&self, _id: &str) -> Result<(), ChangeError> {
        Ok(())
    }

    fn changed(&self) {}
}
