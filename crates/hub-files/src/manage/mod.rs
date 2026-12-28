//! Changing files (PRD-38): the rules every route that writes shares. Names a user types or an
//! upload brings, what clashes with what is already there, putting an item at its name without
//! replacing anything, and which paths Hub keeps to itself.

pub mod conflicts;
pub mod errors;
pub(crate) mod mkdir;
pub mod names;
pub mod place;
pub mod protect;
pub(crate) mod rename;

pub use hub_platform::HostOs as Os;
