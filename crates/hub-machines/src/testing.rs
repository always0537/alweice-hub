//! What the tests of this crate and of those that use it share.

pub mod push;
pub mod remote;
pub mod rig;
pub mod updater;

use std::sync::Arc;

use hub_base::PartEnv;
use hub_base::paths::PathRules;
use hub_base::store::Migration;
use tokio::sync::watch;

use crate::Deps;

pub use rig::MachinesCore;
pub use updater::FakeUpdater;

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    /// With the rules of this part's paths only, a new [`FakeUpdater`] and no browser.
    pub fn for_test(_env: &PartEnv) -> Deps {
        Deps {
            rules: PathRules::new(crate::rules()),
            updater: Arc::new(FakeUpdater::default()),
            browsers: watch::channel(0).0,
        }
    }
}
