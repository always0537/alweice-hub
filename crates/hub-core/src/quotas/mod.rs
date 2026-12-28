//! The quota service is `hub_sessions::quotas`; the test here needs `TestHooks`.

pub use hub_sessions::quotas::*;

#[cfg(test)]
mod tests;
