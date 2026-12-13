//! Web Push (PRD-25): the push core.
// Used by the push API and the notifier (PRD25-S2).
#![cfg_attr(not(test), allow(dead_code))]

mod crypto;
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing;

#[cfg(test)]
mod tests;
