//! The environment variables the user gives the agents (PRD-68): each has a shared value, a value
//! of its own for some agents, or both. A session gets them when its agent starts; the kinds whose
//! settings take variables have them there too, for the agents started in a terminal. The Hub
//! writes those settings ([`sync`]) and never takes a variable out of them that it did not set.
//!
//! The values can be secrets: none is ever logged or in an event, and nothing that holds them has a
//! `Debug` that shows them.

pub(crate) mod api;
mod db;
mod file;
mod sync;

pub(crate) use db::Values;
pub(crate) use sync::{EVERY, Keeper, Syncing};

#[cfg(test)]
mod tests;
