//! A core with the transfers part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`. It has the files and the machines the part works with but not their routes,
//! so a machine that is another core of these can be neither end of a transfer.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub mod machines;

/// Named as in `tests/common` of hub-core, so a test moved from there keeps its `use` lines.
pub mod live {
    pub use hub_base::testing::PASSWORD;
}

pub use hub_base::testing::*;

use std::ops::{Deref, DerefMut};

use hub_base::paths::PathRules;
use hub_transfers::{Deps, Hooks, TransfersState};

/// A type of its own so that it can be a `MachinesCore`.
pub struct TestCore(PartCore<TransfersState, Hooks>);

/// No password is set and there is no other machine.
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
