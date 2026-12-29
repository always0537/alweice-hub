//! What the tests of this crate and of those that use it share.

use hub_base::store::Migration;

use crate::Deps;

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    pub fn for_test() -> Deps {
        Deps {}
    }
}
