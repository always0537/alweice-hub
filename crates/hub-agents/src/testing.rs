//! What the tests of this crate and of those that use it share.

use std::sync::Arc;

use async_trait::async_trait;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::PartEnv;
use hub_base::store::Migration;

use crate::{AgentChanges, ChangeError, Deps};

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    /// With no kind of agent (the crates of the adapters are not this one's to use) and no other
    /// part: removing an agent answers that it is done and leaves it in the list.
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
