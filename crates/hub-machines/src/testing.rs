pub mod push;
pub mod remote;
pub mod rig;
pub mod sessions;
pub mod socket;
pub mod updater;

use std::sync::Arc;

use hub_base::PartEnv;
use hub_base::paths::PathRules;
use hub_base::store::Migration;
use tokio::sync::watch;

use crate::Deps;

pub use rig::MachinesCore;
pub use sessions::FakeSessions;
pub use updater::{Asked, FakeUpdater};

pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    pub fn for_test(_env: &PartEnv) -> Deps {
        Deps {
            rules: PathRules::new(crate::rules()),
            updater: Arc::new(FakeUpdater::default()),
            browsers: watch::channel(0).0,
        }
    }
}
