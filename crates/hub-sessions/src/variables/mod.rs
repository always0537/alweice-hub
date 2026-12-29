//! The environment variables the user gives the agents (PRD-68): each has a shared value, a value
//! of its own for some agents, or both. A session gets them when its agent starts.
//!
//! The values can be secrets: none is ever logged, and nothing that holds them has a `Debug` that
//! shows them.

mod db;

pub(crate) use db::Values;

#[cfg(test)]
mod tests;
