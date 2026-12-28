//! A core with the files part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub use hub_base::testing::*;

use hub_base::paths::PathRules;
use hub_files::{Deps, FilesState, Hooks};

/// These two modules have the names they have in `tests/common` of hub-core, so a test moved from
/// there keeps its `use` lines.
pub mod live {
    pub use hub_base::testing::{PASSWORD, assert_error, send, wait_until};
}

pub mod machines {
    pub use hub_base::testing::{browser, eventually, with_token};
}

pub type TestCore = PartCore<FilesState, Hooks>;

/// No password is set and there is no other machine.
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
