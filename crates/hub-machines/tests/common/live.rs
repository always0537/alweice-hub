pub use hub_base::testing::{PASSWORD, assert_error, wait_until};

use super::TestCore;

pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    let mut c = super::start();
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    c
}

pub fn core() -> TestCore {
    core_with(|_| {})
}
