//! Changing files (PRD-38): the rules every route that writes shares. Names a user types or an
//! upload brings, what clashes with what is already there, putting an item at its name without
//! replacing anything, and which paths Hub keeps to itself.

pub(crate) mod conflicts;
pub(crate) mod errors;
pub(crate) mod mkdir;
pub(crate) mod names;
pub(crate) mod place;
pub(crate) mod protect;
pub(crate) mod rename;

pub(crate) use hub_platform::HostOs as Os;
