//! What the tests of this crate and of those that use it share.

mod fake_mcp;
mod fake_service;

use hub_base::store::Migration;

use crate::Deps;

pub use fake_mcp::{Call, tool};
pub use fake_service::{FakeService, Held, Part, Reply, Seen, Step, state_of};

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    pub fn for_test() -> Deps {
        Deps {}
    }
}
