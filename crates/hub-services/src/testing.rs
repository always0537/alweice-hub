mod fake_mcp;
mod fake_service;
#[cfg(test)]
pub(crate) mod one_service;

use hub_base::paths::PathRules;
use hub_base::store::Migration;
use hub_base::testing::PartCore;

use crate::{Deps, Hooks, ServicesState, assemble, rules};

pub use fake_mcp::{Call, tool};
pub use fake_service::{
    FakeService, Held, Part, Reply, Seen, Step, first_account, requests, state_of,
};

pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

pub fn start(hooks: Hooks) -> PartCore<ServicesState, Hooks> {
    PartCore::start(
        PathRules::new(rules()),
        migrations(),
        hooks,
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move { assemble(&env, Deps::for_test(), hooks).await })
        },
    )
}

impl Deps {
    pub fn for_test() -> Deps {
        Deps {}
    }
}
