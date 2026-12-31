//! The values can be secrets: none is ever logged or in an event, and nothing that holds them has a
//! `Debug` that shows them.

pub(crate) mod api;
mod db;
mod file;
mod sync;

pub(crate) use db::Values;
pub(crate) use sync::{EVERY, Keeper, Syncing};

#[cfg(test)]
mod rig;
#[cfg(test)]
mod tests;
