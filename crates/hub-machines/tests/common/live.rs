//! Named as in `tests/common` of hub-core, so a test moved from there keeps its `use` lines.

pub use hub_base::testing::{PASSWORD, assert_error, wait_until};

use super::TestCore;

/// A core with a password. `configure` may change it before it is served again.
pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    let mut c = super::start();
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    c
}

/// [`core_with`] as it is.
pub fn core() -> TestCore {
    core_with(|_| {})
}
