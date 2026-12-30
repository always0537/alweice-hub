#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;

use hub_base::paths::PathRules;
use hub_files::{Deps, FilesState, Hooks};

pub mod live {
    pub use hub_base::testing::{PASSWORD, assert_error, send, wait_until};
}

pub mod machines {
    pub use hub_base::testing::{browser, eventually, with_token};
}

pub type TestCore = PartCore<FilesState, Hooks>;

pub fn start() -> TestCore {
    PartCore::start(
        PathRules::new(hub_files::rules()),
        hub_files::testing::migrations(),
        Hooks::default(),
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move { hub_files::assemble(&env, Deps::for_test(&env), hooks).await })
        },
    )
}
