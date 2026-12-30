#![allow(dead_code, unused_imports)]

pub mod machines;

pub mod live {
    pub use hub_base::testing::PASSWORD;
}

pub use hub_base::testing::*;

use std::ops::{Deref, DerefMut};

use hub_base::paths::PathRules;
use hub_transfers::{Deps, Hooks, TransfersState};

pub struct TestCore(PartCore<TransfersState, Hooks>);

pub fn start() -> TestCore {
    TestCore(PartCore::start(
        PathRules::new(hub_transfers::rules()),
        hub_transfers::testing::migrations(),
        Hooks::default(),
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move {
                let deps = Deps::for_test(&env).await;
                let part = hub_transfers::assemble(&env, deps, hooks).await?;
                part.state.start_up().await;
                Ok(part)
            })
        },
    ))
}

impl Deref for TestCore {
    type Target = PartCore<TransfersState, Hooks>;

    fn deref(&self) -> &PartCore<TransfersState, Hooks> {
        &self.0
    }
}

impl DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut PartCore<TransfersState, Hooks> {
        &mut self.0
    }
}
